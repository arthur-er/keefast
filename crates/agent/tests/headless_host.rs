//! The Headless host, `keefast-agent serve`, run in-process on a Vault file on disk, and driven
//! over its admin socket as `keefast-agent unlock`, `lock` and `status` drive it: it starts
//! locked, unlocks with the Master key, tells a wrong key from a damaged Vault file, unlocks
//! unattended only when asked to, Merges changes made to the Vault file elsewhere, and calls off a
//! lock still waiting to save when unlocked.

#![cfg(unix)]

mod support;

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use keefast_agent::admin::{
    AdminErrorKind, AdminGroup, AdminReply, AdminRequest, AdminSocket, PairingCreate, PairingRef,
    PairingSummary,
};
use keefast_agent::host::{HeadlessHost, HostConfig, HostState, UnattendedUnlock};
use keefast_agent::{
    AgentCredential, AgentDecision, AgentSettingsExt, AgentUse, DefaultAgentPolicy, NewAgentPairing,
};
use keefast_core::EntryFields;
use keefast_workspace::{LocalStorage, SecretStore, Workspace};
use support::{
    FakeClock, FakeSecretStore, KEEPASSXC_KDBX4, KEY_FILE_KDBX, PASSWORD, VaultFile,
    XML_V2_KEY_FILE,
};
use tempfile::TempDir;

/// A Headless host serving a Vault file, with its admin socket.
struct Served {
    host: Arc<HeadlessHost>,
    socket: PathBuf,
    warnings: Vec<String>,
    _dir: TempDir,
}

impl Served {
    fn ask(&self, request: &AdminRequest) -> AdminReply {
        keefast_agent::admin::send(&self.socket, request).unwrap()
    }

    fn state(&self) -> HostState {
        match self.ask(&AdminRequest::Status) {
            AdminReply::Status(status) => status.state,
            other => panic!("expected the host's status, got {other:?}"),
        }
    }

    fn unlock(&self, password: &str, key_file: Option<&[u8]>) -> AdminReply {
        self.ask(&AdminRequest::unlock(password, key_file, false))
    }
}

fn serve_with(
    file: &VaultFile,
    unattended: Option<UnattendedUnlock>,
    secret_store: Arc<dyn SecretStore>,
) -> Served {
    let workspace = Workspace::new(Arc::new(LocalStorage));
    let (host, warnings) = HeadlessHost::start(
        workspace,
        HostConfig {
            location: file.location(),
            unattended,
            secret_store,
            audit_log: file.audit_log(),
            approvers: keefast_agent::ApproverHub::new(),
            approver_credentials: keefast_agent::ApproverCredentials::in_memory(),
            oauth: keefast_agent::oauth::OAuthServer::in_memory(),
            pairing_requests: true,
        },
    );
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("admin.sock");
    AdminSocket::bind(&socket, None)
        .unwrap()
        .serve(Arc::clone(&host));
    Served {
        host,
        socket,
        warnings,
        _dir: dir,
    }
}

fn serve(file: &VaultFile) -> Served {
    serve_with(file, None, Arc::new(FakeSecretStore::default()))
}

fn error_kind(reply: AdminReply) -> AdminErrorKind {
    match reply {
        AdminReply::Error { kind, .. } => kind,
        other => panic!("expected an error, got {other:?}"),
    }
}

/// Waits up to ten seconds for `done`, as for a change the host picks up on a thread of its own.
fn eventually(mut done: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        if done() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    done()
}

#[test]
fn serve_starts_locked_and_without_warnings() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);

    let served = serve(&file);

    assert_eq!(served.state(), HostState::Locked);
    assert!(served.warnings.is_empty());
    assert!(served.host.agent_settings().is_none());
}

#[test]
fn the_status_names_the_vault_file_served() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);

    let AdminReply::Status(status) = served.ask(&AdminRequest::Status) else {
        panic!("expected the host's status");
    };

    assert_eq!(status.vault, file.path.display().to_string());
    assert!(!status.unattended);
}

#[test]
fn unlocking_with_the_master_key_unlocks_the_vault() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);

    let reply = served.unlock(PASSWORD, None);

    assert!(matches!(reply, AdminReply::Status(ref status) if status.state == HostState::Unlocked));
    assert_eq!(served.state(), HostState::Unlocked);
    assert!(served.host.agent_settings().is_some());
}

#[test]
fn a_wrong_master_key_says_so_and_the_vault_stays_locked() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);

    let reply = served.unlock("not-the-password", None);

    assert_eq!(error_kind(reply), AdminErrorKind::WrongKey);
    assert_eq!(served.state(), HostState::Locked);
}

#[test]
fn a_damaged_vault_file_is_told_apart_from_a_wrong_master_key() {
    let mut damaged = KEEPASSXC_KDBX4.to_vec();
    let middle = damaged.len() / 2;
    damaged.truncate(middle);
    let file = VaultFile::from_fixture(&damaged);
    let served = serve(&file);

    let reply = served.unlock(PASSWORD, None);

    assert_eq!(error_kind(reply), AdminErrorKind::Damaged);
    assert_eq!(served.state(), HostState::Locked);
}

#[test]
fn a_master_key_with_a_key_file_unlocks_with_the_key_files_contents() {
    let file = VaultFile::from_fixture(KEY_FILE_KDBX);
    let served = serve(&file);

    assert_eq!(
        error_kind(served.unlock(PASSWORD, None)),
        AdminErrorKind::WrongKey
    );
    let reply = served.unlock(PASSWORD, Some(XML_V2_KEY_FILE));

    assert!(matches!(reply, AdminReply::Status(_)), "{reply:?}");
    assert_eq!(served.state(), HostState::Unlocked);
}

#[test]
fn lock_locks_the_vault_again() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);
    served.unlock(PASSWORD, None);

    let reply = served.ask(&AdminRequest::Lock);

    assert!(matches!(reply, AdminReply::Status(ref status) if status.state == HostState::Locked));
    assert_eq!(served.state(), HostState::Locked);
    assert!(served.host.agent_settings().is_none());
}

/// The Vault holds a change the host can't save, in a folder it can't write: `lock` fails and
/// leaves it Locking, and `unlock` with the Master key calls the lock off (#254).
#[test]
fn unlock_calls_off_a_lock_waiting_to_save_into_a_read_only_folder() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
    // Migrated to ask on unlock: a change the host saves at once, or tries to.
    workspace
        .set_vault_custom_data(
            vault,
            &[(
                "keefast_DEFAULT_AGENT_POLICY".to_owned(),
                "allow".to_owned(),
            )],
        )
        .unwrap();
    workspace.save_vault(vault).unwrap();
    drop(workspace);
    let folder = file.path.parent().unwrap();
    std::fs::write(folder.join("audit.log"), b"").unwrap();
    let read_only = |read_only: bool| {
        let mode = if read_only { 0o555 } else { 0o755 };
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    read_only(true);
    if std::fs::write(folder.join("probe"), b"").is_ok() {
        // Run as root, which writes to a read-only folder anyway: nothing to test.
        read_only(false);
        return;
    }
    let served = serve(&file);
    served.unlock(PASSWORD, None);
    assert_eq!(
        error_kind(served.ask(&AdminRequest::Lock)),
        AdminErrorKind::Save
    );
    assert_eq!(served.state(), HostState::Locking);

    let reply = served.unlock(PASSWORD, None);

    read_only(false);
    assert!(
        matches!(reply, AdminReply::Status(ref status) if status.state == HostState::Unlocked),
        "{reply:?}"
    );
    assert_eq!(served.state(), HostState::Unlocked);
    assert!(served.host.agent_settings().is_some());
}

#[test]
fn the_admin_socket_is_open_only_to_its_owner() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);

    let mode = std::fs::metadata(&served.socket)
        .unwrap()
        .permissions()
        .mode();

    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn the_admin_socket_can_be_opened_to_an_operator_group() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("admin.sock");
    // SAFETY: getegid has no preconditions.
    let group = unsafe { libc::getegid() };

    let _bound = AdminSocket::bind(&socket, Some(AdminGroup::with_id(group))).unwrap();

    let metadata = std::fs::metadata(&socket).unwrap();
    assert_eq!(metadata.permissions().mode() & 0o777, 0o660);
    assert_eq!(metadata.gid(), group);
}

#[test]
fn unattended_unlock_from_a_key_file_starts_unlocked_and_warns() {
    let file = VaultFile::from_fixture(KEY_FILE_KDBX);
    let key_file = file.path.with_file_name("agents.keyx");
    std::fs::write(&key_file, XML_V2_KEY_FILE).unwrap();
    let store = FakeSecretStore::holding(HeadlessHost::UNATTENDED_PASSWORD, PASSWORD);

    let served = serve_with(
        &file,
        Some(UnattendedUnlock {
            key_file: Some(key_file),
            password: true,
        }),
        store,
    );

    assert_eq!(served.state(), HostState::Unlocked);
    assert!(
        served
            .warnings
            .iter()
            .any(|warning| warning.contains("unattended unlock")),
        "{:?}",
        served.warnings
    );
}

#[test]
fn unattended_unlock_uses_the_password_unlock_remembered() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let store = Arc::new(FakeSecretStore::default());
    let unattended = || {
        Some(UnattendedUnlock {
            key_file: None,
            password: true,
        })
    };
    let first = serve_with(&file, unattended(), store.clone());
    assert_eq!(first.state(), HostState::Locked);
    assert!(first.warnings.len() >= 2, "{:?}", first.warnings);

    first.ask(&AdminRequest::unlock(PASSWORD, None, true));
    drop(first);
    let second = serve_with(&file, unattended(), store.clone());

    assert_eq!(second.state(), HostState::Unlocked);
    assert_eq!(
        store.secret(HeadlessHost::UNATTENDED_PASSWORD).as_deref(),
        Some(PASSWORD)
    );
}

#[test]
fn a_change_made_to_the_vault_file_elsewhere_is_merged_in() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);
    served.unlock(PASSWORD, None);
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (mut desktop, vault) = file.open(&clock);

    desktop
        .set_default_agent_policy(vault, DefaultAgentPolicy::Deny)
        .unwrap();
    desktop.save_vault(vault).unwrap();

    let merged = eventually(|| {
        served.host.agent_settings().unwrap().default_agent_policy() == DefaultAgentPolicy::Deny
    });
    assert!(merged, "the host never Merged the change in");
}

#[test]
fn a_vault_with_agent_pairings_and_decisions_round_trips_through_serve_unchanged() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (mut desktop, vault) = file.open(&clock);
    let root = desktop.readable_vault(vault).unwrap().vault().root().id();
    let agents = desktop.create_group(vault, root, "Agents").unwrap();
    let claude = desktop.create_group(vault, agents, "claude").unwrap();
    desktop.set_agent_group(vault, agents).unwrap();
    let pairing = desktop
        .add_agent_pairing(
            vault,
            NewAgentPairing {
                name: "claude".to_owned(),
                group: claude,
                scope: vec![],
                can_create: true,
                credential: AgentCredential::token("kfa_claudes-token"),
                kind: keefast_agent::PairingKind::Agent,
            },
        )
        .unwrap();
    let entry = desktop
        .create_entry(vault, claude, &EntryFields::default())
        .unwrap();
    let gh = AgentUse::Program("gh".to_owned());
    desktop
        .remember_agent_decision(vault, entry, pairing.id(), &gh, AgentDecision::Allow)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    let before = std::fs::read(&file.path).unwrap();

    let served = serve(&file);
    served.unlock(PASSWORD, None);
    let settings = served.host.agent_settings().unwrap();
    served.ask(&AdminRequest::Lock);

    assert_eq!(settings.agent_group(), Some(agents));
    assert_eq!(settings.pairings().len(), 1);
    assert_eq!(settings.pairings()[0].name(), "claude");
    assert_eq!(
        settings.decision(entry, pairing.id(), &gh),
        Some(AgentDecision::Allow)
    );
    assert_eq!(std::fs::read(&file.path).unwrap(), before);
}

#[test]
fn pairing_add_refuses_a_name_a_live_pairings_own_subgroup_was_renamed_to_and_saves_nothing() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (mut desktop, vault) = file.open(&clock);
    let root = desktop.readable_vault(vault).unwrap().vault().root().id();
    let agents = desktop.create_group(vault, root, "Agents").unwrap();
    desktop.set_agent_group(vault, agents).unwrap();
    let codex = desktop
        .create_agent_pairing(vault, "codex", vec![], false)
        .unwrap();
    desktop
        .rename_group(vault, codex.pairing.group(), "twin")
        .unwrap();
    desktop.save_vault(vault).unwrap();
    drop(desktop);
    let before = std::fs::read(&file.path).unwrap();
    let served = serve(&file);
    served.unlock(PASSWORD, None);

    let refused = served.ask(&AdminRequest::PairingCreate(PairingCreate {
        name: "twin".to_owned(),
        reads: Vec::new(),
        can_create: true,
        agent_group: None,
        kind: keefast_agent::PairingKind::Gateway,
    }));

    let AdminReply::Error { kind, message } = refused else {
        panic!("expected a refusal, got {refused:?}");
    };
    assert_eq!(kind, AdminErrorKind::Pairing);
    assert!(
        message.contains("codex") && message.contains("Agents/twin"),
        "{message}"
    );
    let settings = served.host.agent_settings().unwrap();
    served.ask(&AdminRequest::Lock);
    assert_eq!(settings.pairings().len(), 1);
    assert_eq!(std::fs::read(&file.path).unwrap(), before);
}

#[test]
fn pairing_list_names_no_group_hidden_from_agents_and_pairing_add_refuses_one() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (mut desktop, vault) = file.open(&clock);
    let root = desktop.readable_vault(vault).unwrap().vault().root().id();
    let agents = desktop.create_group(vault, root, "Agents").unwrap();
    let dev = desktop.create_group(vault, root, "Dev").unwrap();
    let private = desktop.create_group(vault, root, "Private").unwrap();
    desktop.create_group(vault, private, "Mail").unwrap();
    desktop.set_agent_group(vault, agents).unwrap();
    desktop
        .create_agent_pairing(vault, "claude", vec![dev, private], false)
        .unwrap();
    desktop
        .set_group_hidden_from_agents(vault, private, true)
        .unwrap();
    desktop.save_vault(vault).unwrap();
    drop(desktop);
    let served = serve(&file);
    served.unlock(PASSWORD, None);

    let listed = served.ask(&AdminRequest::PairingList);
    let refused = served.ask(&AdminRequest::PairingCreate(PairingCreate {
        name: "codex".to_owned(),
        reads: vec!["Private/Mail".to_owned()],
        can_create: false,
        agent_group: None,
        kind: keefast_agent::PairingKind::Agent,
    }));

    let AdminReply::Pairings { pairings, .. } = listed else {
        panic!("expected the pairings, got {listed:?}");
    };
    assert_eq!(pairings[0].reads, ["Dev"]);
    let AdminReply::Error { kind, message } = refused else {
        panic!("expected a refusal, got {refused:?}");
    };
    assert_eq!(kind, AdminErrorKind::Pairing);
    assert!(message.contains("Hidden from Agents"), "{message}");
}

/// A Vault file whose Agent group holds the free Group `claude`, into which two copies of the
/// Vault, neither seeing the other's, each paired an Agent `claude`, a minute apart, then both
/// saved (#270). The ids of the earlier pairing and the later one.
fn two_copies_paired_claude(file: &VaultFile) -> (String, String) {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (mut desktop, vault) = file.open(&clock);
    let root = desktop.readable_vault(vault).unwrap().vault().root().id();
    let agents = desktop.create_group(vault, root, "Agents").unwrap();
    desktop.create_group(vault, agents, "claude").unwrap();
    desktop.set_agent_group(vault, agents).unwrap();
    desktop.save_vault(vault).unwrap();
    drop(desktop);
    let (mut first, first_vault) = file.open(&clock);
    let (mut second, second_vault) = file.open(&clock);
    let pair = |workspace: &mut Workspace, vault| {
        let created = workspace
            .create_agent_pairing(vault, "claude", vec![], true)
            .unwrap();
        clock.advance(Duration::from_secs(60));
        created.pairing.id().as_str().to_owned()
    };
    let earlier = pair(&mut first, first_vault);
    let later = pair(&mut second, second_vault);
    first.save_vault(first_vault).unwrap();
    second.save_vault(second_vault).unwrap();
    (earlier, later)
}

fn listed_pairings(served: &Served) -> Vec<PairingSummary> {
    match served.ask(&AdminRequest::PairingList) {
        AdminReply::Pairings { pairings, .. } => pairings,
        other => panic!("expected the pairings, got {other:?}"),
    }
}

#[test]
fn pairing_list_shows_ids_and_which_earlier_pairing_holds_a_merged_pairings_group_and_name() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (earlier, later) = two_copies_paired_claude(&file);
    let served = serve(&file);
    served.unlock(PASSWORD, None);

    let pairings = listed_pairings(&served);

    let of = |id: &str| pairings.iter().find(|pairing| pairing.id == id).unwrap();
    let held_by = Some(PairingRef {
        id: earlier.clone(),
        name: "claude".to_owned(),
    });
    assert_eq!(of(&earlier).subgroup_held_by, None);
    assert_eq!(of(&earlier).name_held_by, None);
    assert_eq!(of(&later).subgroup_held_by, held_by);
    assert_eq!(of(&later).name_held_by, held_by);
}

#[test]
fn pairing_revoke_refuses_a_name_two_pairings_have_and_revokes_one_named_by_its_id() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (earlier, later) = two_copies_paired_claude(&file);
    let served = serve(&file);
    served.unlock(PASSWORD, None);

    let refused = served.ask(&AdminRequest::PairingRevoke {
        name: "claude".to_owned(),
    });
    let AdminReply::Error { kind, message } = refused else {
        panic!("expected a refusal, got {refused:?}");
    };
    assert_eq!(kind, AdminErrorKind::Pairing);
    assert!(
        message.contains("2 pairings are called claude"),
        "{message}"
    );
    assert!(message.contains("id"), "{message}");
    assert_eq!(listed_pairings(&served).len(), 2);

    let revoked = served.ask(&AdminRequest::PairingRevoke {
        name: later.clone(),
    });

    let AdminReply::Pairings { pairings, .. } = revoked else {
        panic!("expected the pairings, got {revoked:?}");
    };
    let ids: Vec<&str> = pairings.iter().map(|pairing| pairing.id.as_str()).collect();
    assert_eq!(ids, [earlier.as_str()]);
}

#[test]
fn pairing_rename_gives_a_merged_pairing_a_new_subgroup_and_name_and_refuses_any_other() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (earlier, later) = two_copies_paired_claude(&file);
    let served = serve(&file);
    served.unlock(PASSWORD, None);

    let taken = served.ask(&AdminRequest::PairingRename {
        pairing: later.clone(),
        name: "claude".to_owned(),
    });
    let not_merged = served.ask(&AdminRequest::PairingRename {
        pairing: earlier.clone(),
        name: "other".to_owned(),
    });
    let renamed = served.ask(&AdminRequest::PairingRename {
        pairing: later.clone(),
        name: "laptop-2".to_owned(),
    });

    assert_eq!(error_kind(taken), AdminErrorKind::Pairing);
    assert_eq!(error_kind(not_merged), AdminErrorKind::Pairing);
    let AdminReply::Pairings { pairings, .. } = renamed else {
        panic!("expected the pairings, got {renamed:?}");
    };
    let moved = pairings.iter().find(|pairing| pairing.id == later).unwrap();
    assert_eq!(moved.name, "laptop-2");
    assert_eq!(moved.subgroup_held_by, None);
    assert_eq!(moved.name_held_by, None);
    let settings = served.host.agent_settings().unwrap();
    let earlier = settings
        .pairings()
        .iter()
        .find(|pairing| pairing.id().as_str() == earlier)
        .unwrap();
    let moved = settings
        .pairings()
        .iter()
        .find(|pairing| pairing.id().as_str() == later)
        .unwrap();
    assert_ne!(moved.own_subgroup(), earlier.own_subgroup());
    assert!(moved.own_subgroup().is_some());
    // Saved, as every change made here is: the Vault file has it once the host is locked.
    served.ask(&AdminRequest::Lock);
    let clock = FakeClock::at_unix_seconds(1_900_001_000);
    let (reopened, vault) = file.open(&clock);
    let saved = reopened.agent_settings(vault).unwrap();
    let moved = saved
        .pairings()
        .iter()
        .find(|pairing| pairing.id().as_str() == later)
        .unwrap();
    assert_eq!(moved.name(), "laptop-2");
    let group = reopened
        .readable_vault(vault)
        .unwrap()
        .vault()
        .group(moved.own_subgroup().unwrap())
        .unwrap()
        .name()
        .to_owned();
    assert_eq!(group, "laptop-2");
}

/// A Vault with no Agent group, as it is once the one chosen is in the Recycle Bin, and a live
/// Agent pairing `codex` whose own subgroup the user moved to `Agents` and renamed `twin`.
fn vault_without_an_agent_group(file: &VaultFile) {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let (mut desktop, vault) = file.open(&clock);
    let root = desktop.readable_vault(vault).unwrap().vault().root().id();
    let old = desktop.create_group(vault, root, "Old agents").unwrap();
    let agents = desktop.create_group(vault, root, "Agents").unwrap();
    desktop.set_agent_group(vault, old).unwrap();
    let codex = desktop
        .create_agent_pairing(vault, "codex", vec![], false)
        .unwrap();
    desktop
        .move_group(vault, codex.pairing.group(), agents)
        .unwrap();
    desktop
        .rename_group(vault, codex.pairing.group(), "twin")
        .unwrap();
    desktop.delete_group(vault, old).unwrap();
    assert_eq!(desktop.agent_settings(vault).unwrap().agent_group(), None);
    desktop.save_vault(vault).unwrap();
}

/// Asks the host serving `file`, a Vault [`vault_without_an_agent_group`] made, to create a
/// pairing as `create` says, with `--agent-group Agents` unless it names another, and checks it
/// was refused without setting the Agent group or saving the Vault file. The refusal's message.
fn refused_pairing_add_with_an_agent_group(file: &VaultFile, create: PairingCreate) -> String {
    let before = std::fs::read(&file.path).unwrap();
    let served = serve(file);
    served.unlock(PASSWORD, None);

    let refused = served.ask(&AdminRequest::PairingCreate(PairingCreate {
        agent_group: create.agent_group.clone().or(Some("Agents".to_owned())),
        ..create
    }));

    let AdminReply::Error { kind, message } = refused else {
        panic!("expected a refusal, got {refused:?}");
    };
    assert_eq!(kind, AdminErrorKind::Pairing);
    let settings = served.host.agent_settings().unwrap();
    served.ask(&AdminRequest::Lock);
    assert_eq!(settings.agent_group(), None, "{message}");
    assert_eq!(settings.pairings().len(), 1, "{message}");
    assert_eq!(std::fs::read(&file.path).unwrap(), before, "{message}");
    message
}

fn named(name: &str) -> PairingCreate {
    PairingCreate {
        name: name.to_owned(),
        reads: Vec::new(),
        can_create: false,
        agent_group: None,
        kind: keefast_agent::PairingKind::Agent,
    }
}

#[test]
fn pairing_add_refused_for_a_slash_in_its_name_sets_no_agent_group_and_saves_nothing() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    vault_without_an_agent_group(&file);

    let message = refused_pairing_add_with_an_agent_group(&file, named("a/b"));

    assert!(message.contains('/'), "{message}");
}

#[test]
fn pairing_add_refused_for_an_empty_name_sets_no_agent_group_and_saves_nothing() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    vault_without_an_agent_group(&file);

    let message = refused_pairing_add_with_an_agent_group(&file, named("  "));

    assert!(message.contains("needs a name"), "{message}");
}

#[test]
fn pairing_add_refused_for_a_taken_name_sets_no_agent_group_and_saves_nothing() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    vault_without_an_agent_group(&file);

    let message = refused_pairing_add_with_an_agent_group(&file, named("codex"));

    assert!(message.contains("exists already"), "{message}");
}

#[test]
fn pairing_add_refused_for_a_live_pairings_own_subgroup_sets_no_agent_group_and_saves_nothing() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    vault_without_an_agent_group(&file);

    let message = refused_pairing_add_with_an_agent_group(&file, named("twin"));

    assert!(
        message.contains("codex") && message.contains("Agents/twin"),
        "{message}"
    );
}

#[test]
fn pairing_add_refused_for_a_group_it_reads_sets_no_agent_group_and_saves_nothing() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    vault_without_an_agent_group(&file);

    let message = refused_pairing_add_with_an_agent_group(
        &file,
        PairingCreate {
            reads: vec!["No such Group".to_owned()],
            ..named("claude")
        },
    );

    assert!(message.contains("No such Group"), "{message}");
}

#[test]
fn pairing_add_with_an_agent_group_in_the_recycle_bin_is_refused_and_saves_nothing() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    vault_without_an_agent_group(&file);

    for path in [
        "Recycle Bin",
        "Recycle Bin/Old agents",
        "Recycle Bin/New agents",
    ] {
        let message = refused_pairing_add_with_an_agent_group(
            &file,
            PairingCreate {
                agent_group: Some(path.to_owned()),
                ..named("claude")
            },
        );

        assert!(
            message.contains(path) && message.contains("in the Recycle Bin"),
            "{message}"
        );
    }
}
