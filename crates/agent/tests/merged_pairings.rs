//! Two copies of a Vault that each make a pairing in the same free Group of the Agent group, or
//! by the same name, and then Merge (#270): the earlier pairing, by when it was made and then
//! by the lower id, keeps the Group and the name, on every copy and whichever copy saves first,
//! the two decided apart. A later one made with the earlier one's Group needs a new subgroup: it
//! isn't revoked, but reaches nothing in that Group through any tool, its Pairing scope and
//! Standing approvals included, until the user renames it into a new subgroup, which leaves its
//! approvals and remembered decisions there behind. A later one with only the earlier one's
//! name needs a new name, and keeps its own subgroup. A Vault already in that state is read the
//! same way when opened.

mod support;

use std::sync::Arc;
use std::time::Duration;

use keefast_agent::gateway::{GatewayError, GatewaySession, NewLogin, Resolve, reference};
use keefast_agent::{
    AgentCredential, AgentDecision, AgentError, AgentPairingId, AgentRequest, AgentSession,
    AgentSettingsError, AgentSettingsExt, AgentUse, Approval, CreateEntry, EarlierPairing,
    NewAgentPairing, PairingKind, PairingScope, StandingApproval, StandingApprovalsExt, UseSecrets,
    reaches_group, unattended_scope,
};
use keefast_core::{EntryFields, EntryId, GroupId};
use keefast_workspace::{VaultId, Workspace};
use secrecy::SecretString;
use support::{FakeApprover, FakeClock, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile};

/// Which copy of the Vault saves first, so Merges the other into the file second.
#[derive(Debug, Clone, Copy)]
enum Order {
    EarlierSavesFirst,
    LaterSavesFirst,
}

const ORDERS: [Order; 2] = [Order::EarlierSavesFirst, Order::LaterSavesFirst];

/// A Vault file whose Agent group, `Agents`, holds a free Group `claude`, one no pairing holds,
/// with an Entry `token` in it.
struct Fixture {
    file: VaultFile,
    clock: Arc<FakeClock>,
    agents: GroupId,
    free: GroupId,
    token: EntryId,
}

impl Fixture {
    fn new() -> Self {
        let clock = FakeClock::at_unix_seconds(1_900_000_000);
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (mut workspace, vault) = file.open(&clock);
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let free = workspace.create_group(vault, agents, "claude").unwrap();
        let token = add(&mut workspace, vault, free, "token");
        workspace.save_vault(vault).unwrap();
        Self {
            file,
            clock,
            agents,
            free,
            token,
        }
    }

    /// Opens two copies of the Vault, runs `earlier` on one, then, a minute later, `later` on
    /// the other, which hasn't seen it, and saves both in `order`. The Vault file as both
    /// copies leave it, opened afresh, with the ids of the pairings each made.
    fn on_two_copies(
        &self,
        order: Order,
        earlier: impl FnOnce(&mut Workspace, VaultId) -> AgentPairingId,
        later: impl FnOnce(&mut Workspace, VaultId) -> AgentPairingId,
    ) -> (Workspace, VaultId, AgentPairingId, AgentPairingId) {
        let (mut first, first_vault) = self.file.open(&self.clock);
        let (mut second, second_vault) = self.file.open(&self.clock);
        let earlier = earlier(&mut first, first_vault);
        self.clock.advance(Duration::from_secs(60));
        let later = later(&mut second, second_vault);
        self.clock.advance(Duration::from_secs(60));
        match order {
            Order::EarlierSavesFirst => {
                first.save_vault(first_vault).unwrap();
                second.save_vault(second_vault).unwrap();
            }
            Order::LaterSavesFirst => {
                second.save_vault(second_vault).unwrap();
                first.save_vault(first_vault).unwrap();
            }
        }
        let (reopened, vault) = self.file.open(&self.clock);
        (reopened, vault, earlier, later)
    }
}

fn add(workspace: &mut Workspace, vault: VaultId, group: GroupId, title: &str) -> EntryId {
    let fields = EntryFields {
        title: title.to_owned(),
        password: SecretString::from(format!("{title}-secret-value")),
        ..EntryFields::default()
    };
    workspace.create_entry(vault, group, &fields).unwrap()
}

fn pair_agent(
    name: &str,
    scope: Vec<GroupId>,
) -> impl FnOnce(&mut Workspace, VaultId) -> AgentPairingId {
    move |workspace, vault| {
        workspace
            .create_agent_pairing(vault, name, scope, true)
            .unwrap()
            .pairing
            .id()
            .clone()
    }
}

fn needs_new_subgroup(
    workspace: &Workspace,
    vault: VaultId,
    pairing: &AgentPairingId,
) -> Option<EarlierPairing> {
    let settings = workspace.agent_settings(vault).unwrap();
    settings
        .pairing(pairing)
        .unwrap()
        .needs_new_subgroup()
        .cloned()
}

fn needs_new_name(
    workspace: &Workspace,
    vault: VaultId,
    pairing: &AgentPairingId,
) -> Option<EarlierPairing> {
    let settings = workspace.agent_settings(vault).unwrap();
    settings.pairing(pairing).unwrap().needs_new_name().cloned()
}

fn earlier_pairing(id: &AgentPairingId, name: &str) -> Option<EarlierPairing> {
    Some(EarlierPairing {
        id: id.clone(),
        name: name.to_owned(),
    })
}

/// A Standing approval for `group` with no end.
fn approval(group: GroupId) -> StandingApproval {
    StandingApproval {
        group,
        ends_at: None,
        shells: false,
    }
}

/// Writes a pairing into the Vault as another copy's Merge leaves it, named `name` and made with
/// `group`, `created` seconds after the epoch, or before creation times were kept for `None`.
fn merged_in(
    workspace: &mut Workspace,
    vault: VaultId,
    id: &str,
    name: &str,
    group: GroupId,
    created: Option<i64>,
) -> AgentPairingId {
    let mut json = serde_json::json!({
        "name": name,
        "group": group.to_hex(),
        "create": true,
        "token_sha256": keefast_agent::token_hash(&format!("kfa_{id}")),
    });
    if let Some(created) = created {
        json["created"] = created.into();
    }
    workspace
        .set_vault_custom_data(
            vault,
            &[(format!("keefast_AGENT_PAIRING_{id}"), json.to_string())],
        )
        .unwrap();
    let settings = workspace.agent_settings(vault).unwrap();
    settings
        .pairings()
        .iter()
        .find(|pairing| pairing.id().as_str() == id)
        .unwrap()
        .id()
        .clone()
}

/// The titles of the Entries `pairing`'s Agent sees in `list_secrets`.
fn listed(shared: &SharedVault, pairing: &AgentPairingId) -> Vec<String> {
    let session = AgentSession::new(pairing.clone(), Arc::new(MemoryAudit::default()));
    let reply = session.handle(shared, AgentRequest::ListSecrets).unwrap();
    reply.into_secrets().into_iter().map(|s| s.title).collect()
}

fn create(shared: &SharedVault, pairing: &AgentPairingId, title: &str) -> Result<(), AgentError> {
    let session = AgentSession::new(pairing.clone(), Arc::new(MemoryAudit::default()));
    let request = CreateEntry {
        title: title.to_owned(),
        ..CreateEntry::default()
    };
    session
        .handle(shared, AgentRequest::CreateEntry(request))
        .map(|_| ())
}

fn run(shared: &SharedVault, pairing: &AgentPairingId, entry: EntryId) -> Result<(), AgentError> {
    let session = AgentSession::new(pairing.clone(), Arc::new(MemoryAudit::default()));
    let request = UseSecrets {
        references: vec![format!("{}#password", entry.to_hex())],
        command: vec!["gh".to_owned()],
    };
    session
        .handle(shared, AgentRequest::UseSecrets(request))
        .map(|_| ())
}

/// That `earlier` keeps its own subgroup, reading `own` there and creating in it, and that
/// `later` reaches nothing in `group`, the Group it was made with, `entry` there included,
/// through its scope or a Standing approval either, and has no own subgroup to write in.
fn assert_earlier_keeps(
    shared: &SharedVault,
    (earlier, own): (&AgentPairingId, EntryId),
    (later, group, entry): (&AgentPairingId, GroupId, EntryId),
) {
    {
        let workspace = shared.workspace();
        let open = workspace.readable_vault(shared.vault).unwrap().vault();
        let settings = workspace.agent_settings(shared.vault).unwrap();
        let earliers = PairingScope::of(open, earlier, PairingKind::Agent).unwrap();
        assert!(earliers.own_path().is_some());
        assert!(earliers.entry(own).is_some_and(|found| found.own));
        let later_pairing = settings.pairing(later).unwrap();
        let laters = PairingScope::of(open, later, later_pairing.kind()).unwrap();
        assert_eq!(laters.own_path(), None);
        assert!(laters.entry(entry).is_none());
        assert!(laters.group(&group.to_hex()).is_err());
        assert_eq!(later_pairing.own_subgroup(), None);
        assert!(!reaches_group(
            open,
            later_pairing,
            settings.agent_group(),
            group
        ));
        assert!(!unattended_scope(open, &settings, later_pairing).contains(&group));
    }
    assert!(listed(shared, earlier).contains(&title_of(shared, own)));
    create(shared, earlier, "made by the earlier").unwrap();
}

fn title_of(shared: &SharedVault, entry: EntryId) -> String {
    let workspace = shared.workspace();
    workspace
        .entry(shared.vault, entry)
        .unwrap()
        .title()
        .to_owned()
}

#[test]
fn two_copies_pairing_into_one_free_group_leave_it_to_the_earlier_pairing_after_a_merge() {
    for order in ORDERS {
        let fixture = Fixture::new();
        let agents = fixture.agents;
        let free = fixture.free;
        let (mut workspace, vault, earlier, later) = fixture.on_two_copies(
            order,
            pair_agent("claude", vec![]),
            // The later one reads the whole Agent group too, and works unattended in the Group
            // it took: neither brings it back to the earlier one's Entries.
            move |workspace, vault| {
                let id = pair_agent("claude", vec![agents])(workspace, vault);
                workspace
                    .set_standing_approval(vault, &id, approval(free))
                    .unwrap();
                id
            },
        );

        assert_eq!(
            needs_new_subgroup(&workspace, vault, &earlier),
            None,
            "{order:?}"
        );
        assert_eq!(
            needs_new_name(&workspace, vault, &earlier),
            None,
            "{order:?}"
        );
        let held_by = earlier_pairing(&earlier, "claude");
        assert_eq!(
            needs_new_subgroup(&workspace, vault, &later),
            held_by,
            "{order:?}"
        );
        assert_eq!(
            needs_new_name(&workspace, vault, &later),
            held_by,
            "{order:?}"
        );
        // Nor can it be given a Standing approval there again, though its scope covers it.
        assert!(
            matches!(
                workspace.set_standing_approval(vault, &later, approval(free)),
                Err(AgentSettingsError::NotInPairingScope)
            ),
            "{order:?}"
        );
        let shared = SharedVault::new(workspace, vault);
        assert!(
            !listed(&shared, &later).contains(&"token".to_owned()),
            "{order:?}"
        );
        assert!(
            matches!(
                run(&shared, &later, fixture.token),
                Err(AgentError::UnknownReference(_))
            ),
            "{order:?}"
        );
        assert!(
            matches!(
                create(&shared, &later, "mine"),
                Err(AgentError::NotOwnEntry(_))
            ),
            "{order:?}"
        );
        assert_earlier_keeps(
            &shared,
            (&earlier, fixture.token),
            (&later, free, fixture.token),
        );
    }
}

#[test]
fn two_copies_pairing_the_same_name_in_new_groups_leave_the_name_to_the_earlier_pairing() {
    for order in ORDERS {
        let fixture = Fixture::new();
        // No free Group by that name: each copy makes its own `codex`.
        let (mut workspace, vault, earlier, later) = fixture.on_two_copies(
            order,
            pair_agent("codex", vec![]),
            pair_agent("codex", vec![]),
        );

        let settings = workspace.agent_settings(vault).unwrap();
        let earlier_group = settings.pairing(&earlier).unwrap().group();
        let later_group = settings.pairing(&later).unwrap().group();
        assert_ne!(earlier_group, later_group, "{order:?}");
        // Each keeps its own subgroup: only the name is the earlier one's.
        assert_eq!(
            needs_new_subgroup(&workspace, vault, &later),
            None,
            "{order:?}"
        );
        assert_eq!(
            needs_new_name(&workspace, vault, &later),
            earlier_pairing(&earlier, "codex"),
            "{order:?}"
        );
        assert_eq!(
            needs_new_name(&workspace, vault, &earlier),
            None,
            "{order:?}"
        );
        let earliers = add(&mut workspace, vault, earlier_group, "earlier's own");
        add(&mut workspace, vault, later_group, "later's own");

        assert!(
            matches!(
                workspace.rename_merged_pairing(vault, &later, "codex"),
                Err(AgentSettingsError::PairingNameTaken(_))
            ),
            "{order:?}"
        );
        let renamed = workspace
            .rename_merged_pairing(vault, &later, "codex-2")
            .unwrap();
        assert_eq!(renamed.name(), "codex-2", "{order:?}");
        assert_eq!(renamed.needs_new_name(), None, "{order:?}");
        assert_eq!(renamed.own_subgroup(), Some(later_group), "{order:?}");

        let shared = SharedVault::new(workspace, vault);
        assert_eq!(listed(&shared, &later), ["later's own"], "{order:?}");
        create(&shared, &later, "mine").unwrap();
        assert!(
            !listed(&shared, &earlier).contains(&"later's own".to_owned()),
            "{order:?}"
        );
        assert!(listed(&shared, &earlier).contains(&title_of(&shared, earliers)));
        create(&shared, &earlier, "made by the earlier").unwrap();
    }
}

#[test]
fn a_pairing_that_keeps_its_group_but_not_its_name_is_renamed_where_it_is() {
    // Three copies Merged: `a` made with a Group of its own; another `a`, later, made with the
    // free Group; and `claude`, later still, made with the free Group too. The second keeps the
    // free Group, which it was first to, and needs only a new name; the third needs a new
    // subgroup, as the second holds its Group, whatever their names.
    let fixture = Fixture::new();
    let (mut workspace, vault) = fixture.file.open(&fixture.clock);
    let own = workspace.create_group(vault, fixture.agents, "a").unwrap();
    let first = merged_in(
        &mut workspace,
        vault,
        &"1".repeat(32),
        "a",
        own,
        Some(1_900_000_000),
    );
    let second = merged_in(
        &mut workspace,
        vault,
        &"2".repeat(32),
        "a",
        fixture.free,
        Some(1_900_000_060),
    );
    let third = merged_in(
        &mut workspace,
        vault,
        &"3".repeat(32),
        "claude",
        fixture.free,
        Some(1_900_000_120),
    );
    workspace.save_vault(vault).unwrap();
    let (mut workspace, vault) = fixture.file.open(&fixture.clock);

    assert_eq!(needs_new_subgroup(&workspace, vault, &first), None);
    assert_eq!(needs_new_name(&workspace, vault, &first), None);
    assert_eq!(needs_new_subgroup(&workspace, vault, &second), None);
    assert_eq!(
        needs_new_name(&workspace, vault, &second),
        earlier_pairing(&first, "a")
    );
    assert_eq!(
        needs_new_subgroup(&workspace, vault, &third),
        earlier_pairing(&second, "a")
    );
    assert_eq!(needs_new_name(&workspace, vault, &third), None);

    // Renaming the second neither moves it nor finds the free Group taken: it is its own.
    let renamed = workspace
        .rename_merged_pairing(vault, &second, "b")
        .unwrap();
    assert_eq!(renamed.own_subgroup(), Some(fixture.free));
    assert_eq!(renamed.needs_new_name(), None);
    assert_eq!(
        needs_new_subgroup(&workspace, vault, &third),
        earlier_pairing(&second, "b")
    );
    let moved = workspace.rename_merged_pairing(vault, &third, "c").unwrap();
    assert_eq!(moved.needs_new_subgroup(), None);
    assert_ne!(moved.own_subgroup(), Some(fixture.free));
    workspace.save_vault(vault).unwrap();

    let shared = SharedVault::new(workspace, vault);
    assert!(listed(&shared, &second).contains(&"token".to_owned()));
    assert!(!listed(&shared, &third).contains(&"token".to_owned()));
    create(&shared, &third, "in its new subgroup").unwrap();
}

#[test]
fn a_gateway_paired_into_a_free_group_renamed_on_another_copy_has_no_access_after_a_merge() {
    // The issue's reproduction: one copy pairs the Agent `claude` into the free Group `claude`;
    // the other, which hasn't seen it, renames that Group to `y` and pairs the Gateway `y`.
    for order in ORDERS {
        let fixture = Fixture::new();
        let free = fixture.free;
        let (workspace, vault, earlier, later) = fixture.on_two_copies(
            order,
            pair_agent("claude", vec![]),
            move |workspace, vault| {
                workspace.rename_group(vault, free, "y").unwrap();
                let created = workspace
                    .create_gateway_pairing(vault, "y", vec![], true)
                    .unwrap();
                assert_eq!(created.pairing.group(), free);
                created.pairing.id().clone()
            },
        );

        assert_eq!(
            needs_new_subgroup(&workspace, vault, &later),
            earlier_pairing(&earlier, "claude"),
            "{order:?}"
        );
        assert_eq!(needs_new_name(&workspace, vault, &later), None, "{order:?}");
        let shared = SharedVault::new(workspace, vault);
        let gateway = GatewaySession::new(later.clone(), Arc::new(MemoryAudit::default()));
        assert!(
            gateway.list(&*shared).unwrap().items.is_empty(),
            "{order:?}"
        );
        let field: Resolve =
            serde_json::from_value(serde_json::json!({ "field": "password" })).unwrap();
        assert!(
            matches!(
                gateway.resolve(&*shared, &reference(fixture.token), &field),
                Err(GatewayError::NotFound)
            ),
            "{order:?}"
        );
        let login: NewLogin = serde_json::from_value(serde_json::json!({
            "title": "Fly.io",
            "password": "fly-secret-value",
            "website": "https://fly.io",
        }))
        .unwrap();
        assert!(
            matches!(
                gateway.create_login(&*shared, &login),
                Err(GatewayError::ReadOnly)
            ),
            "{order:?}"
        );
        let whoami = serde_json::to_value(gateway.whoami(&*shared).unwrap()).unwrap();
        assert_eq!(whoami["subgroups"], serde_json::json!([]), "{order:?}");
        assert_earlier_keeps(
            &shared,
            (&earlier, fixture.token),
            (&later, free, fixture.token),
        );
    }
}

#[test]
fn two_pairings_made_in_the_same_second_leave_the_group_to_the_lower_id_when_the_vault_opens() {
    let fixture = Fixture::new();
    let (mut workspace, vault) = fixture.file.open(&fixture.clock);
    let mut ids: Vec<AgentPairingId> = ["claude", "codex"]
        .into_iter()
        .map(|name| {
            workspace
                .add_agent_pairing(
                    vault,
                    NewAgentPairing {
                        name: name.to_owned(),
                        group: fixture.free,
                        scope: vec![],
                        can_create: true,
                        credential: AgentCredential::token(&format!("kfa_{name}")),
                        kind: PairingKind::Agent,
                    },
                )
                .unwrap()
                .id()
                .clone()
        })
        .collect();
    workspace.save_vault(vault).unwrap();
    ids.sort();
    let [lower, higher] = [ids[0].clone(), ids[1].clone()];

    let (reopened, vault) = fixture.file.open(&fixture.clock);

    assert_eq!(needs_new_subgroup(&reopened, vault, &lower), None);
    assert!(needs_new_subgroup(&reopened, vault, &higher).is_some_and(|n| n.id == lower));
    let shared = SharedVault::new(reopened, vault);
    assert_earlier_keeps(
        &shared,
        (&lower, fixture.token),
        (&higher, fixture.free, fixture.token),
    );
}

#[test]
fn a_pairing_stored_before_creation_times_were_kept_counts_as_made_first() {
    let fixture = Fixture::new();
    let (mut workspace, vault) = fixture.file.open(&fixture.clock);
    let made = workspace
        .create_agent_pairing(vault, "claude", vec![], true)
        .unwrap()
        .pairing;
    // An older keefast's pairing in the same Group, with an id higher than any random one.
    let older = merged_in(
        &mut workspace,
        vault,
        &"f".repeat(32),
        "older",
        fixture.free,
        None,
    );

    let settings = workspace.agent_settings(vault).unwrap();
    let older = settings.pairing(&older).unwrap();
    assert_eq!(older.created(), None);
    assert_eq!(older.needs_new_subgroup(), None);
    let made = settings.pairing(made.id()).unwrap();
    assert_eq!(
        made.needs_new_subgroup(),
        earlier_pairing(older.id(), "older").as_ref()
    );
}

#[test]
fn two_pairings_stored_before_creation_times_were_kept_leave_the_group_to_the_lower_id() {
    for ids in [["0", "f"], ["f", "0"]] {
        let fixture = Fixture::new();
        let (mut workspace, vault) = fixture.file.open(&fixture.clock);
        for id in ids {
            merged_in(
                &mut workspace,
                vault,
                &id.repeat(32),
                id,
                fixture.free,
                None,
            );
        }
        workspace.save_vault(vault).unwrap();
        let (reopened, vault) = fixture.file.open(&fixture.clock);
        let settings = reopened.agent_settings(vault).unwrap();
        let lower = settings
            .pairings()
            .iter()
            .find(|p| p.name() == "0")
            .unwrap()
            .id()
            .clone();
        let higher = settings
            .pairings()
            .iter()
            .find(|p| p.name() == "f")
            .unwrap()
            .id()
            .clone();

        assert_eq!(
            needs_new_subgroup(&reopened, vault, &lower),
            None,
            "{ids:?}"
        );
        assert_eq!(
            needs_new_subgroup(&reopened, vault, &higher),
            earlier_pairing(&lower, "0"),
            "{ids:?}"
        );
        let shared = SharedVault::new(reopened, vault);
        assert_earlier_keeps(
            &shared,
            (&lower, fixture.token),
            (&higher, fixture.free, fixture.token),
        );
    }
}

#[test]
fn a_pairing_given_a_new_subgroup_works_there_and_loses_its_standing_approval_on_the_old_one() {
    let fixture = Fixture::new();
    let agents = fixture.agents;
    let free = fixture.free;
    let (mut workspace, vault, earlier, later) = fixture.on_two_copies(
        Order::LaterSavesFirst,
        pair_agent("claude", vec![]),
        move |workspace, vault| {
            let id = pair_agent("claude", vec![agents])(workspace, vault);
            workspace
                .set_standing_approval(vault, &id, approval(free))
                .unwrap();
            id
        },
    );

    assert!(matches!(
        workspace.rename_merged_pairing(vault, &later, "claude"),
        Err(AgentSettingsError::PairingNameTaken(_))
    ));
    assert!(matches!(
        workspace.rename_merged_pairing(vault, &earlier, "other"),
        Err(AgentSettingsError::NotMergedTwice)
    ));
    let moved = workspace
        .rename_merged_pairing(vault, &later, "codex")
        .unwrap();
    workspace.save_vault(vault).unwrap();

    assert_eq!(moved.name(), "codex");
    assert_eq!(moved.needs_new_subgroup(), None);
    assert_eq!(moved.needs_new_name(), None);
    assert_ne!(moved.own_subgroup(), Some(free));
    let settings = workspace.agent_settings(vault).unwrap();
    assert!(settings.standing_approval(&later, free).is_none());
    let open = workspace.readable_vault(vault).unwrap().vault();
    let scope = PairingScope::of(open, &later, PairingKind::Agent).unwrap();
    assert_eq!(scope.own_path(), Some("Agents/codex/"));
    // It reads the earlier pairing's Group through its scope, the whole Agent group, as the
    // user gave it, but writes nothing there and isn't Unattended there.
    assert!(scope.entry(fixture.token).is_some_and(|found| !found.own));
    assert_eq!(
        settings.pairing(&earlier).unwrap().own_subgroup(),
        Some(free)
    );
    let shared = SharedVault::new(workspace, vault);
    create(&shared, &later, "in its new subgroup").unwrap();
    // Asked about rather than allowed, with no Approver to ask: its old approval is gone.
    let refused = run(&shared, &later, fixture.token);
    assert!(
        matches!(refused, Err(AgentError::NotAllowed { .. })),
        "{refused:?}"
    );
}

#[test]
fn a_pairing_renamed_into_a_new_subgroup_keeps_no_approval_or_decision_below_the_group_it_left() {
    for order in ORDERS {
        let fixture = Fixture::new();
        let agents = fixture.agents;
        let token = fixture.token;
        let (mut workspace, vault) = fixture.file.open(&fixture.clock);
        let sub = workspace.create_group(vault, fixture.free, "sub").unwrap();
        workspace.save_vault(vault).unwrap();
        drop(workspace);
        // The later one reads the whole Agent group, works unattended in `claude/sub`, and was
        // allowed to run `gh` with `token` for good: all made while it held `claude`.
        let gh = AgentUse::Program("gh".to_owned());
        let (mut workspace, vault, earlier, later) = fixture.on_two_copies(
            order,
            pair_agent("claude", vec![]),
            move |workspace, vault| {
                let id = pair_agent("claude", vec![agents])(workspace, vault);
                workspace
                    .set_standing_approval(vault, &id, approval(sub))
                    .unwrap();
                workspace
                    .remember_agent_decision(vault, token, &id, &gh, AgentDecision::Allow)
                    .unwrap();
                id
            },
        );

        workspace
            .rename_merged_pairing(vault, &later, "codex")
            .unwrap();
        workspace.save_vault(vault).unwrap();

        let settings = workspace.agent_settings(vault).unwrap();
        assert_eq!(
            settings.pairing(&earlier).unwrap().own_subgroup(),
            Some(fixture.free),
            "{order:?}"
        );
        assert!(
            settings.standing_approval(&later, sub).is_none(),
            "{order:?}"
        );
        assert_eq!(
            settings.decision(token, &later, &AgentUse::Program("gh".to_owned())),
            None,
            "{order:?}"
        );
        // An Entry the user adds there afterwards, as the earlier pairing's: the later one reads
        // it through its scope, but never uses it unasked.
        let added = add(&mut workspace, vault, sub, "earlier's, in sub");
        let shared = SharedVault::new(workspace, vault);
        let refused = run(&shared, &later, added);
        assert!(
            matches!(refused, Err(AgentError::NotAllowed { .. })),
            "{order:?}: {refused:?}"
        );
        let refused = run(&shared, &later, token);
        assert!(
            matches!(refused, Err(AgentError::NotAllowed { .. })),
            "{order:?}: {refused:?}"
        );
    }
}

#[test]
fn an_answer_to_remember_given_after_a_merge_moved_the_pairing_out_of_the_entrys_group_is_not_kept()
{
    // The user is asked about `token` while the pairing holds `claude`. Meanwhile a Merge brings
    // in an earlier pairing of `claude`, and the pairing is renamed into a subgroup of its own.
    // Only then does the user allow it, and ask to remember that.
    let fixture = Fixture::new();
    let (mut workspace, vault) = fixture.file.open(&fixture.clock);
    let pairing = pair_agent("claude", vec![])(&mut workspace, vault);
    let shared = SharedVault::new(workspace, vault);
    let approver = FakeApprover::answering([Approval::Allow { remember: true }]);
    let during = Arc::clone(&shared);
    let moved = pairing.clone();
    let free = fixture.free;
    approver.while_asked(move || {
        let mut workspace = during.workspace();
        merged_in(
            &mut workspace,
            during.vault,
            &"0".repeat(32),
            "older",
            free,
            None,
        );
        workspace
            .rename_merged_pairing(during.vault, &moved, "codex")
            .unwrap();
    });
    let session = AgentSession::new(pairing.clone(), Arc::new(MemoryAudit::default()))
        .with_approver(approver);

    let used = session.handle(
        &*shared,
        AgentRequest::UseSecrets(UseSecrets {
            references: vec![format!("{}#password", fixture.token.to_hex())],
            command: vec!["gh".to_owned()],
        }),
    );

    assert!(used.is_err(), "{used:?}");
    let workspace = shared.workspace();
    let settings = workspace.agent_settings(vault).unwrap();
    assert_eq!(
        settings.decision(fixture.token, &pairing, &AgentUse::Program("gh".to_owned())),
        None
    );
}
