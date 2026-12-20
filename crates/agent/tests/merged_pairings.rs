//! Two copies of a Vault that each make a pairing in the same free Group of the Agent group, or
//! by the same name, and then Merge (#270): the earlier pairing, by when it was made and then
//! by the lower id, keeps the Group and the name, on every copy and whichever copy saves first.
//! The later one needs a new subgroup: it isn't revoked, but reaches nothing in that Group
//! through any tool, its Pairing scope and Standing approvals included, until the user gives it
//! a new subgroup. A Vault already in that state is read the same way when opened.

mod support;

use std::sync::Arc;
use std::time::Duration;

use keefast_agent::gateway::{GatewayError, GatewaySession, NewLogin, Resolve, reference};
use keefast_agent::{
    AgentCredential, AgentError, AgentPairingId, AgentRequest, AgentSession, AgentSettingsError,
    AgentSettingsExt, CreateEntry, NeedsNewSubgroup, NewAgentPairing, PairingKind, PairingScope,
    StandingApproval, StandingApprovalsExt, UseSecrets, reaches_group, unattended_scope,
};
use keefast_core::{EntryFields, EntryId, GroupId};
use keefast_workspace::{VaultId, Workspace};
use secrecy::SecretString;
use support::{FakeClock, KEEPASSXC_KDBX4, MemoryAudit, SharedVault, VaultFile};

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
) -> Option<NeedsNewSubgroup> {
    let settings = workspace.agent_settings(vault).unwrap();
    settings
        .pairing(pairing)
        .unwrap()
        .needs_new_subgroup()
        .cloned()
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
        let (workspace, vault, earlier, later) = fixture.on_two_copies(
            order,
            pair_agent("claude", vec![]),
            // The later one reads the whole Agent group too, and works unattended in the Group
            // it took: neither brings it back to the earlier one's Entries.
            move |workspace, vault| {
                let id = pair_agent("claude", vec![agents])(workspace, vault);
                let approval = StandingApproval {
                    group: free,
                    ends_at: None,
                    shells: false,
                };
                workspace
                    .set_standing_approval(vault, &id, approval)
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
            needs_new_subgroup(&workspace, vault, &later),
            Some(NeedsNewSubgroup {
                earlier: earlier.clone(),
                earlier_name: "claude".to_owned(),
                same_subgroup: true,
            }),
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
        assert_eq!(
            needs_new_subgroup(&workspace, vault, &later),
            Some(NeedsNewSubgroup {
                earlier: earlier.clone(),
                earlier_name: "codex".to_owned(),
                same_subgroup: false,
            }),
            "{order:?}"
        );
        let own = add(&mut workspace, vault, earlier_group, "earlier's own");
        let left = add(&mut workspace, vault, later_group, "later's own");
        let shared = SharedVault::new(workspace, vault);
        assert!(listed(&shared, &later).is_empty(), "{order:?}");
        assert!(
            matches!(
                create(&shared, &later, "mine"),
                Err(AgentError::NotOwnEntry(_))
            ),
            "{order:?}"
        );
        assert_earlier_keeps(&shared, (&earlier, own), (&later, later_group, left));
    }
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
            Some(NeedsNewSubgroup {
                earlier: earlier.clone(),
                earlier_name: "claude".to_owned(),
                same_subgroup: true,
            }),
            "{order:?}"
        );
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
    assert!(needs_new_subgroup(&reopened, vault, &higher).is_some_and(|n| n.earlier == lower));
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
    let older = "f".repeat(32);
    let json = serde_json::json!({
        "name": "older",
        "group": fixture.free.to_hex(),
        "create": true,
        "token_sha256": keefast_agent::token_hash("kfa_older"),
    });
    workspace
        .set_vault_custom_data(
            vault,
            &[(format!("keefast_AGENT_PAIRING_{older}"), json.to_string())],
        )
        .unwrap();

    let settings = workspace.agent_settings(vault).unwrap();
    let older = settings
        .pairings()
        .iter()
        .find(|p| p.name() == "older")
        .unwrap();
    assert_eq!(older.created(), None);
    assert_eq!(older.needs_new_subgroup(), None);
    let made = settings.pairing(made.id()).unwrap();
    assert!(
        made.needs_new_subgroup()
            .is_some_and(|n| n.earlier_name == "older")
    );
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
                .set_standing_approval(
                    vault,
                    &id,
                    StandingApproval {
                        group: free,
                        ends_at: None,
                        shells: false,
                    },
                )
                .unwrap();
            id
        },
    );

    assert!(matches!(
        workspace.give_new_subgroup(vault, &later, "claude"),
        Err(AgentSettingsError::PairingNameTaken(_))
    ));
    assert!(matches!(
        workspace.give_new_subgroup(vault, &earlier, "other"),
        Err(AgentSettingsError::HasOwnSubgroup)
    ));
    let moved = workspace.give_new_subgroup(vault, &later, "codex").unwrap();
    workspace.save_vault(vault).unwrap();

    assert_eq!(moved.name(), "codex");
    assert_eq!(moved.needs_new_subgroup(), None);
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
