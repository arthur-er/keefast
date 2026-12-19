//! Unlocking a Headless host that is waiting to save before it locks (#254): a Vault with
//! unsaved changes whose Vault file can't be written stays Locking after `lock`, and `unlock`
//! with its Master key calls the lock off, keeping the unsaved changes to be saved. A wrong
//! Master key calls nothing off, and a save that goes through as the unlock arrives leaves the
//! host either locked and then unlocked as usual, or unlocked, never Locking.
//!
//! The Vault file is a real file, read and written through the local Storage provider, which
//! the tests can make refuse writes, as a read-only mount refuses them, on every platform.

mod support;

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use keefast_agent::host::{HeadlessHost, HostConfig, HostState, UnlockError};
use keefast_agent::{
    AgentError, AgentRequest, AgentSettingsExt, AuditOutcome, DecidingRule, StandingApprovalItem,
    UseSecrets,
};
use keefast_core::EntryFields;
use keefast_workspace::{
    LocalStorage, Revision, StorageError, StorageProvider, StoredFile, UnlockSecrets,
    VaultLocation, Watch, WatchError, Workspace,
};
use secrecy::SecretString;
use support::{FakeClock, FakeSecretStore, KEEPASSXC_KDBX4, PASSWORD, VaultFile};

const DEPLOY: &str = "Dev/deploy key#password";
const DEPLOY_KEY: &str = "deploy key-secret-value";

/// The local filesystem, except that it can refuse writes, and hold the next read or write
/// until the test lets it go.
#[derive(Default)]
struct Disk {
    refuse_writes: AtomicBool,
    held_read: Mutex<Option<Hold>>,
    held_write: Mutex<Option<Hold>>,
}

/// A read or write held: it says when it is reached, and waits to be let go.
struct Hold {
    reached: Sender<()>,
    released: Receiver<()>,
}

/// The test's end of a [`Hold`].
struct Held {
    reached: Receiver<()>,
    release: Sender<()>,
}

impl Held {
    fn wait_until_reached(&self) {
        self.reached
            .recv_timeout(Duration::from_secs(30))
            .expect("the held call was never reached");
    }

    fn release(self) {
        let _ = self.release.send(());
    }
}

impl Disk {
    fn refuse_writes(&self, refuse: bool) {
        self.refuse_writes.store(refuse, Ordering::SeqCst);
    }

    fn hold(slot: &Mutex<Option<Hold>>) -> Held {
        let (reached, reached_rx) = mpsc::channel();
        let (release, released) = mpsc::channel();
        *slot.lock().unwrap() = Some(Hold { reached, released });
        Held {
            reached: reached_rx,
            release,
        }
    }

    fn hold_next_read(&self) -> Held {
        Self::hold(&self.held_read)
    }

    fn hold_next_write(&self) -> Held {
        Self::hold(&self.held_write)
    }

    fn wait_if_held(slot: &Mutex<Option<Hold>>) {
        let hold = slot.lock().unwrap().take();
        if let Some(hold) = hold {
            let _ = hold.reached.send(());
            let _ = hold.released.recv_timeout(Duration::from_secs(30));
        }
    }
}

impl StorageProvider for Disk {
    fn read(&self, location: &VaultLocation) -> Result<StoredFile, StorageError> {
        Self::wait_if_held(&self.held_read);
        LocalStorage.read(location)
    }

    fn canonical(&self, location: &VaultLocation) -> VaultLocation {
        LocalStorage.canonical(location)
    }

    fn write(
        &self,
        location: &VaultLocation,
        bytes: &[u8],
        expected: Option<&Revision>,
    ) -> Result<Revision, StorageError> {
        Self::wait_if_held(&self.held_write);
        if self.refuse_writes.load(Ordering::SeqCst) {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied).into());
        }
        LocalStorage.write(location, bytes, expected)
    }

    fn create(&self, location: &VaultLocation, bytes: &[u8]) -> Result<Revision, StorageError> {
        LocalStorage.create(location, bytes)
    }

    fn watch(
        &self,
        location: &VaultLocation,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Option<Watch>, WatchError> {
        LocalStorage.watch(location, on_change)
    }
}

/// A Headless host serving a Vault an older keefast saved with a Default agent policy of
/// always allow, whose Agent pairing `claude` reaches the Whole Vault, with no Approver online.
struct Served {
    host: Arc<HeadlessHost>,
    disk: Arc<Disk>,
    token: String,
    /// The Standing approvals the unlock migrated always allow to, before the host was asked
    /// to lock.
    migrated: Vec<StandingApprovalItem>,
    file: VaultFile,
}

impl Served {
    fn start() -> Self {
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
        let root = workspace.readable_vault(vault).unwrap().vault().root().id();
        let agents = workspace.create_group(vault, root, "Agents").unwrap();
        let dev = workspace.create_group(vault, root, "Dev").unwrap();
        workspace.set_agent_group(vault, agents).unwrap();
        let claude = workspace
            .create_agent_pairing(vault, "claude", vec![root], false)
            .unwrap();
        let fields = EntryFields {
            title: "deploy key".to_owned(),
            password: SecretString::from(DEPLOY_KEY),
            ..EntryFields::default()
        };
        workspace.create_entry(vault, dev, &fields).unwrap();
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

        let disk = Arc::new(Disk::default());
        let (host, _) = HeadlessHost::start(
            Workspace::new(disk.clone()),
            HostConfig {
                location: file.location(),
                unattended: None,
                secret_store: Arc::new(FakeSecretStore::default()),
                audit_log: file.audit_log(),
                approvers: keefast_agent::ApproverHub::new(),
                approver_credentials: keefast_agent::ApproverCredentials::in_memory(),
                oauth: keefast_agent::oauth::OAuthServer::in_memory(),
                pairing_requests: true,
            },
        );
        Self {
            host,
            disk,
            token: claude.token.to_string(),
            migrated: Vec::new(),
            file,
        }
    }

    /// Serves the Vault and unlocks it while its Vault file can't be written, so the
    /// migration of always allow it makes on unlock is left unsaved; then asks it to lock,
    /// which can't save it either, so the host is left Locking.
    fn locking() -> Self {
        let mut served = Self::start();
        served.disk.refuse_writes(true);
        served.host.unlock(master_key()).unwrap();
        assert_eq!(served.host.status().state, HostState::Unlocked);
        served.migrated = served.approvals();
        assert!(!served.migrated.is_empty(), "the unlock migrated nothing");
        let locked = served.host.lock();
        assert!(locked.is_err(), "the lock saved the Vault after all");
        assert_eq!(served.host.status().state, HostState::Locking);
        served
    }

    fn state(&self) -> HostState {
        self.host.status().state
    }

    /// `keefast-agent run -- deploy`'s request for the deploy key, through the host.
    fn use_deploy_key(&self) -> Result<Vec<String>, AgentError> {
        let request = AgentRequest::UseSecrets(UseSecrets {
            references: vec![DEPLOY.to_owned()],
            command: vec!["deploy".to_owned()],
        });
        let reply = self.host.handle_agent(&self.token, request)?;
        Ok(reply
            .into_values()
            .iter()
            .map(|value| value.value().to_owned())
            .collect())
    }

    /// The Standing approvals `claude` has in the Vault the host holds.
    fn approvals(&self) -> Vec<StandingApprovalItem> {
        let settings = self.host.agent_settings().unwrap();
        let claude = settings.pairing_with_token(&self.token).unwrap();
        settings.standing_approvals(claude.id()).cloned().collect()
    }

    /// The Default agent policy the Vault file holds, read as another keefast would.
    fn saved_policy(&self) -> Option<String> {
        let (workspace, vault) = self.file.open(&FakeClock::at_unix_seconds(1_900_000_000));
        workspace
            .readable_vault(vault)
            .unwrap()
            .vault()
            .custom_data()
            .find(|(key, _)| key == "keefast_DEFAULT_AGENT_POLICY")
            .map(|(_, value)| value)
    }
}

fn master_key() -> UnlockSecrets {
    UnlockSecrets::password(PASSWORD)
}

#[test]
fn unlocking_a_host_waiting_to_save_before_it_locks_calls_the_lock_off() {
    let served = Served::locking();
    assert!(matches!(served.use_deploy_key(), Err(AgentError::Locked)));

    served.host.unlock(master_key()).unwrap();

    assert_eq!(served.state(), HostState::Unlocked);
    assert_eq!(served.use_deploy_key().unwrap(), [DEPLOY_KEY]);
}

#[test]
fn the_unsaved_changes_are_kept_and_migrated_once_and_saved_once_the_vault_file_is_writable() {
    let served = Served::locking();

    served.host.unlock(master_key()).unwrap();

    assert_eq!(served.approvals(), served.migrated);
    assert_eq!(served.use_deploy_key().unwrap(), [DEPLOY_KEY]);
    let decided: Vec<_> = served
        .host
        .audit_records(10)
        .unwrap()
        .iter()
        .map(|record| (record.outcome, record.decided_by))
        .collect();
    assert_eq!(
        decided,
        [(AuditOutcome::Allowed, Some(DecidingRule::StandingApproval))]
    );
    assert_eq!(served.saved_policy().as_deref(), Some("allow"));

    served.disk.refuse_writes(false);
    served.host.lock().unwrap();

    assert_eq!(served.state(), HostState::Locked);
    assert_eq!(served.saved_policy().as_deref(), Some("ask"));
    served.host.unlock(master_key()).unwrap();
    assert_eq!(served.approvals(), served.migrated);
}

#[test]
fn a_lock_called_off_can_be_asked_for_again_and_waits_to_save_again() {
    let served = Served::locking();
    served.host.unlock(master_key()).unwrap();

    let locked = served.host.lock();

    assert!(locked.is_err());
    assert_eq!(served.state(), HostState::Locking);
    served.host.unlock(master_key()).unwrap();
    assert_eq!(served.state(), HostState::Unlocked);
}

#[test]
fn a_wrong_master_key_or_none_calls_no_lock_off_and_is_refused_as_on_a_locked_host() {
    let served = Served::locking();
    let locked = Served::start();

    for wrong in ["not-the-password", ""] {
        let refused = served.host.unlock(UnlockSecrets::password(wrong));
        let refused_locked = locked.host.unlock(UnlockSecrets::password(wrong));

        assert_eq!(refused, Err(UnlockError::WrongKey), "{wrong:?}");
        assert_eq!(refused, refused_locked, "{wrong:?}");
        assert_eq!(served.state(), HostState::Locking);
        assert!(matches!(served.use_deploy_key(), Err(AgentError::Locked)));
    }
}

/// The save goes through and the Vault locks while the unlock checks the Master key: the
/// unlock then unlocks the Vault as it unlocks a locked one, from the Vault file just saved.
#[test]
fn an_unlock_that_arrives_as_the_save_locks_the_vault_unlocks_it_as_usual() {
    let served = Arc::new(Served::locking());
    let read = served.disk.hold_next_read();
    let unlocking = Arc::clone(&served);
    let unlocked = thread::spawn(move || unlocking.host.unlock(master_key()));
    read.wait_until_reached();

    served.disk.refuse_writes(false);
    served.host.lock().unwrap();
    assert_eq!(served.state(), HostState::Locked);
    read.release();

    assert_eq!(unlocked.join().unwrap(), Ok(()));
    assert_eq!(served.state(), HostState::Unlocked);
    assert_eq!(served.use_deploy_key().unwrap(), [DEPLOY_KEY]);
    assert_eq!(served.saved_policy().as_deref(), Some("ask"));
    assert_eq!(served.approvals(), served.migrated);
}

/// The unlock calls the lock off while a save is still being written: the Vault stays
/// unlocked once the save goes through.
#[test]
fn a_save_that_goes_through_after_the_unlock_called_the_lock_off_leaves_the_vault_unlocked() {
    let served = Arc::new(Served::locking());
    served.disk.refuse_writes(false);
    let write = served.disk.hold_next_write();
    let locking = Arc::clone(&served);
    let locked = thread::spawn(move || locking.host.lock());
    write.wait_until_reached();
    assert_eq!(served.state(), HostState::Locking);

    served.host.unlock(master_key()).unwrap();
    assert_eq!(served.state(), HostState::Unlocked);
    write.release();

    locked.join().unwrap().unwrap();
    assert_eq!(served.state(), HostState::Unlocked);
    assert_eq!(served.use_deploy_key().unwrap(), [DEPLOY_KEY]);
    assert_eq!(served.approvals(), served.migrated);
    assert_eq!(served.saved_policy().as_deref(), Some("ask"));
}
