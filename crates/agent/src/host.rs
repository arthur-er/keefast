//! The Headless host (`keefast-agent serve`): keefast with no window, serving one Vault to
//! Agents (ADR 0012).
//!
//! It starts locked, and stays so until someone unlocks it with the Master key over the admin
//! socket (`keefast-agent unlock`), so that a reboot or a stolen disk doesn't hand the Vault's
//! secrets to anyone. Only an operator who opts in to unattended unlock gives that up, from a
//! Key file or the OS secret store, and is warned at startup. A Vault that can't lock until its
//! unsaved changes are saved is kept unlocked by an unlock with its Master key, as the desktop
//! app's Cancel keeps it.
//!
//! Like the desktop app, it Merges changes made to the Vault file elsewhere: a local Vault file
//! is watched, and a Dropbox one checked on the Workspace's schedule. It never calls
//! `note_activity`, and never idle-locks: nobody is at its keyboard.
//!
//! A Vault an older keefast set to always allow is migrated to Standing approvals when it is
//! unlocked, and again after each Merge, which can bring always allow back, then saved at once
//! ([`AgentSettingsExt::migrate_always_allow`]). If it can't be saved, the migrated Vault still
//! decides each use, and the save is retried with the next one.

use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::Duration;

use keefast_core::OpenError;
use keefast_workspace::{
    Clipboard, OpenVaultError, PendingSave, SecretStore, SecretStoreError, UnlockSecrets,
    UnsavedLock, VaultId, VaultLocation, Workspace, settled_vault_file_changes,
};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};

use keefast_core::{GroupId, Vault};

use crate::approver::{Approver, ApproverCredentials, ApproverHub, ConsentAnswer, ConsentPrompt};
use crate::audit::{AuditAction, AuditLog, AuditOutcome, AuditRecord, AuditSink};
use crate::gateway::{GatewayError, GatewaySession};
use crate::oauth::{
    ACCESS_TOKEN_PREFIX, AuthorizeError, AuthorizeRequest, BegunConsent, CONSENT_LIFETIME,
    ConsentError, IssuedTokens, OAuthServer, PendingConsent, TokenError, TokenRequest,
};
use crate::pairing_request::{
    Approval, ApproveError, BegunPairingRequest, ConfirmStep, ConfirmedPairing,
    PairingRequestAnswer, PairingRequestAsk, PairingRequestError, PairingRequestPrompt,
    PairingRequestState, PairingRequests, PendingPairingRequest, RequestGroup, shown_name,
};
use crate::scope::{GroupPathError, group_path, hidden_group};
use crate::{
    AgentError, AgentPairingId, AgentReply, AgentRequest, AgentSession, AgentSettings,
    AgentSettingsError, AgentSettingsExt, PairingKind, StandingApproval, StandingApprovalsExt,
    VaultAccess,
};

/// How a Headless host is set up.
pub struct HostConfig {
    /// The Vault file it serves.
    pub location: VaultLocation,
    /// Unlocking without anyone typing the Master key, if the operator opted in.
    pub unattended: Option<UnattendedUnlock>,
    /// The OS secret store, where an unattended unlock's password is kept.
    pub secret_store: Arc<dyn SecretStore>,
    /// Where every Agent's list and use is recorded, in the host's state directory.
    pub audit_log: Arc<AuditLog>,
    /// The desktop keefasts asked about uses no decision answers.
    pub approvers: Arc<ApproverHub>,
    /// Who may connect as an Approver, in the host's state directory.
    pub approver_credentials: ApproverCredentials,
    /// The MCP clients paired by OAuth and their tokens, in the host's state directory.
    pub oauth: OAuthServer,
    /// Whether tools on other machines may ask for an Agent pairing (`keefast-agent connect`):
    /// off, the request endpoints answer as if absent.
    pub pairing_requests: bool,
}

/// Whose a bearer token is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenOwner {
    /// A pairing's, of this kind: an Agent pairing's own token or an OAuth access token, or a
    /// Gateway pairing's token.
    Pairing(AgentPairingId, PairingKind),
    /// Nobody's: refuse it.
    Unknown,
    /// Perhaps an Agent pairing's, but its hash is in the Vault, which is locked.
    Locked,
}

/// What the user chose when approving an OAuth client's consent: the new Agent pairing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingChoice {
    pub name: String,
    /// The other subgroups of the Agent group it reads, by name.
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub can_create: bool,
}

/// An OAuth client's consent approved: the Agent pairing it pairs as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedConsent {
    pub client: String,
    pub pairing: String,
    /// Whether the client had that pairing already, so nothing new was made.
    pub again: bool,
}

/// Why a consent couldn't be approved or denied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConsentApprovalError {
    #[error(transparent)]
    Consent(#[from] ConsentError),
    #[error("the Vault is locked, and Agent pairings are kept in it: unlock it first")]
    Locked,
    #[error(transparent)]
    Pairing(#[from] AgentSettingsError),
    #[error("the Agent group has no subgroup called {0}")]
    NoSubgroup(String),
    /// A subgroup named is Hidden from Agents, refused as `pairing add` refuses it.
    #[error(transparent)]
    Scope(#[from] GroupPathError),
    #[error("{0}")]
    Save(String),
}

/// Why an Approver's answer to a pairing request wasn't taken. The request waits on, unless it
/// is gone.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairingAnswerError {
    #[error("the pairing request was answered already, or it expired")]
    Gone,
    #[error("the Vault is locked, and Agent pairings are kept in it: unlock it first")]
    Locked,
    #[error("the Vault has no Agent group: choose one in its settings first")]
    NoAgentGroup,
    #[error("the Vault has no Group {0} outside the Recycle Bin")]
    NoGroup(String),
    #[error("{0} is Hidden from Agents: no pairing reaches it while it is")]
    HiddenGroup(String),
    #[error("that isn't the code keefast-agent connect printed: type the code it printed")]
    WrongCode,
    #[error(
        "the code was typed wrong too many times, so keefast denied the request: run \
         keefast-agent connect again"
    )]
    TooManyWrongCodes,
}

/// Why a requester's confirmation made no pairing. Unless the request is gone, it may confirm
/// again.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairingConfirmError {
    #[error("keefast has no token waiting to be confirmed for that request")]
    Gone,
    #[error("the pairing is being made: confirm again in a moment")]
    Busy,
    #[error("the Vault is locked, and Agent pairings are kept in it: unlock it first")]
    Locked,
    #[error("a Group the Approver chose is no longer in the Vault")]
    NoGroup,
    #[error(transparent)]
    Pairing(#[from] AgentSettingsError),
    #[error("{0}")]
    Save(String),
}

/// How often, at most, the audit log gets a record of the pairing requests refused at once or
/// left unanswered: a stranger can make those, so they are counted rather than logged each.
pub const UNANSWERED_SUMMARY_EVERY: Duration = Duration::from_secs(60 * 60);

/// The pairing requests refused at once or left unanswered since the last summary record, and
/// when that was, in the Workspace's time (Unix seconds).
#[derive(Default)]
struct Unanswered {
    count: u64,
    written: Option<i64>,
}

/// Where an unattended unlock finds the Master key at startup. Anyone who can read these can
/// open the Vault without its Master key, so the Vault loses its protection at rest.
#[derive(Debug, Clone, Default)]
pub struct UnattendedUnlock {
    /// The Master key's Key file.
    pub key_file: Option<PathBuf>,
    /// Whether the Master key has a password, kept in the OS secret store under
    /// [`HeadlessHost::UNATTENDED_PASSWORD`] by `keefast-agent unlock --remember`.
    pub password: bool,
}

/// Whether the Vault is unlocked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostState {
    Locked,
    Unlocked,
    /// Asked to lock, but its unsaved changes couldn't be saved yet. Agents are shut out
    /// already; it locks once they are saved, unless an unlock with the Master key calls the
    /// lock off.
    Locking,
}

/// What `keefast-agent status` shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostStatus {
    pub state: HostState,
    /// The Vault file served.
    pub vault: String,
    /// Whether unattended unlock is on.
    pub unattended: bool,
}

/// Why the Vault couldn't be unlocked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UnlockError {
    #[error("the Master key is wrong: check the password and the Key file")]
    WrongKey,
    #[error("the Vault file is damaged or not a Vault file: {0}")]
    Damaged(String),
    #[error("the Key file can't be used: {0}")]
    KeyFile(String),
    #[error("the Vault file can't be read: {0}")]
    Storage(String),
}

impl From<OpenVaultError> for UnlockError {
    fn from(error: OpenVaultError) -> Self {
        match error {
            OpenVaultError::Vault(OpenError::WrongKey) => Self::WrongKey,
            OpenVaultError::Vault(error) => Self::Damaged(error.to_string()),
            OpenVaultError::KeyFileNotFound(_)
            | OpenVaultError::KeyFileUnreadable(_)
            | OpenVaultError::KeyFile(_) => Self::KeyFile(error.to_string()),
            OpenVaultError::Storage(error) => Self::Storage(error.to_string()),
            // Handled before: the Vault is unlocked already.
            OpenVaultError::AlreadyOpen(_) => Self::Storage(error.to_string()),
        }
    }
}

/// A Headless host serving one Vault file.
pub struct HeadlessHost {
    inner: Mutex<Inner>,
    location: VaultLocation,
    unattended: bool,
    secret_store: Arc<dyn SecretStore>,
    audit_log: Arc<AuditLog>,
    approvers: Arc<ApproverHub>,
    approver_credentials: ApproverCredentials,
    oauth: OAuthServer,
    pairing_requests: PairingRequests,
    takes_pairing_requests: bool,
    unanswered: Mutex<Unanswered>,
}

struct Inner {
    workspace: Workspace,
    /// The served Vault's id, once it was first unlocked; it keeps it when locked.
    vault: Option<VaultId>,
}

impl HeadlessHost {
    /// The name the password for unattended unlock is kept under in the OS secret store.
    pub const UNATTENDED_PASSWORD: &str = "agent-unattended-unlock";

    /// Starts serving the Vault file through `workspace`, locked unless unattended unlock is on
    /// and works. Returns warnings for the operator: that unattended unlock is on, and why it
    /// failed if it did.
    pub fn start(workspace: Workspace, config: HostConfig) -> (Arc<Self>, Vec<String>) {
        let host = Arc::new(Self {
            inner: Mutex::new(Inner {
                workspace,
                vault: None,
            }),
            location: config.location,
            unattended: config.unattended.is_some(),
            secret_store: config.secret_store,
            audit_log: config.audit_log,
            pairing_requests: PairingRequests::new(config.approvers.timeout()),
            takes_pairing_requests: config.pairing_requests,
            unanswered: Mutex::new(Unanswered::default()),
            approvers: config.approvers,
            approver_credentials: config.approver_credentials,
            oauth: config.oauth,
        });
        host.watch_vault_file();
        host.sync_online_vault();
        let mut warnings = Vec::new();
        if let Some(unattended) = config.unattended {
            warnings.push(
                "unattended unlock is on: the Vault opens without anyone typing its Master key, \
                 so whoever can read this machine's disk or OS secret store can open it too"
                    .to_owned(),
            );
            if let Err(why) = host.unlock_unattended(unattended) {
                warnings.push(format!(
                    "unattended unlock failed, so the Vault stays locked: {why}"
                ));
            }
        }
        (host, warnings)
    }

    fn unlock_unattended(&self, unattended: UnattendedUnlock) -> Result<(), String> {
        let password = if unattended.password {
            match self.secret_store.get(Self::UNATTENDED_PASSWORD) {
                Ok(Some(password)) => password,
                Ok(None) => {
                    return Err("no password is remembered for it yet: \
                                unlock once with `keefast-agent unlock --remember`"
                        .to_owned());
                }
                Err(error) => return Err(error.to_string()),
            }
        } else {
            SecretString::from(String::new())
        };
        let secrets = UnlockSecrets::new(password, unattended.key_file);
        self.unlock(secrets).map_err(|error| error.to_string())
    }

    /// Unlocks the Vault. Unlocking a Vault already unlocked changes nothing.
    ///
    /// A Vault waiting to lock until its unsaved changes are saved ([`HostState::Locking`]) is
    /// kept unlocked instead, its changes still to be saved, as the desktop app's Cancel keeps
    /// it: but only once the Master key is checked against the Vault file, as unlocking a
    /// locked Vault checks it, so that a wrong one calls nothing off.
    pub fn unlock(&self, secrets: UnlockSecrets) -> Result<(), UnlockError> {
        loop {
            let (pending, was_locking) = {
                let inner = self.lock_inner();
                if inner.unlocked().is_some() {
                    return Ok(());
                }
                let location = self.location.clone();
                if inner.locking().is_some() {
                    let check = inner.workspace.begin_key_check(location, secrets.clone())?;
                    (check, true)
                } else {
                    match inner.workspace.begin_open(location, secrets.clone()) {
                        Ok(pending) => (pending, false),
                        Err(OpenVaultError::AlreadyOpen(_)) => return Ok(()),
                        Err(error) => return Err(error.into()),
                    }
                }
            };
            // Deriving the key is slow: status requests are answered meanwhile, and the save
            // the Vault waits on may go through.
            let unlocked = pending.unlock()?;
            let saves = {
                let mut inner = self.lock_inner();
                if let Some(id) = inner.locking() {
                    // A Headless host's locks are all asked for, so each can be called off.
                    inner.workspace.answer_lock(id, UnsavedLock::Cancel);
                    eprintln!(
                        "keefast-agent: unlocked while waiting to save before locking: the lock \
                         is called off, and the unsaved changes are still to be saved"
                    );
                } else if was_locking {
                    if inner.unlocked().is_none() {
                        // The save went through meanwhile and the Vault locked: unlock it as
                        // any locked Vault, from the Vault file just saved.
                        continue;
                    }
                } else if let Some(id) = inner.workspace.add_unlocked(unlocked) {
                    // A Headless host never sees the OS lock, so the unlock is always added.
                    inner.vault = Some(id);
                }
                // A Merge made while the Vault waited to lock wasn't migrated, as it was shut
                // to Agents: it is now. One migrated already changes nothing.
                inner.migrate_always_allow()
            };
            report(self.run_saves(saves));
            return Ok(());
        }
    }

    /// Keeps `password` in the OS secret store for unattended unlock.
    pub fn remember_password(&self, password: &SecretString) -> Result<(), SecretStoreError> {
        self.secret_store.set(Self::UNATTENDED_PASSWORD, password)
    }

    /// Locks the Vault, saving its unsaved changes first. Agents are shut out at once; if the
    /// save fails, the Vault stays [`HostState::Locking`] until a later save succeeds, or
    /// [`Self::unlock`] calls the lock off.
    pub fn lock(&self) -> Result<(), String> {
        self.write_counts();
        let saves = {
            let mut inner = self.lock_inner();
            let Some(id) = inner.vault else {
                return Ok(());
            };
            let workspace = &mut inner.workspace;
            let mut saves = workspace.lock_all(&mut NoClipboard);
            if workspace.vault(id).is_some_and(|open| open.is_locking()) {
                saves.extend(workspace.answer_lock(id, UnsavedLock::Save));
            }
            saves
        };
        self.run_saves(saves)
    }

    pub fn status(&self) -> HostStatus {
        let inner = self.lock_inner();
        let state = match inner.vault.and_then(|id| inner.workspace.vault(id)) {
            Some(open) if open.is_locking() => HostState::Locking,
            Some(_) => HostState::Unlocked,
            None => HostState::Locked,
        };
        HostStatus {
            state,
            vault: describe(&self.location),
            unattended: self.unattended,
        }
    }

    /// Runs `f` on the Workspace and the served Vault, if it is unlocked; `None` if it is
    /// locked or locking.
    pub fn with_vault<T>(&self, f: impl FnOnce(&mut Workspace, VaultId) -> T) -> Option<T> {
        let mut inner = self.lock_inner();
        let id = inner.unlocked()?;
        Some(f(&mut inner.workspace, id))
    }

    /// Runs `f` on the Workspace and the served Vault, if it is unlocked, then saves the Vault,
    /// so that what an operator changed is in the Vault file before they hear it is done.
    /// `None` if it is locked or locking; else `f`'s answer, and whether the save worked.
    pub fn edit<T>(
        &self,
        f: impl FnOnce(&mut Workspace, VaultId) -> T,
    ) -> Option<(T, Result<(), String>)> {
        let (answer, saves) = {
            let mut inner = self.lock_inner();
            let id = inner.unlocked()?;
            let answer = f(&mut inner.workspace, id);
            let saves = if inner
                .workspace
                .vault(id)
                .is_some_and(|open| open.has_unsaved_changes())
            {
                inner.workspace.begin_save(id).ok().into_iter().collect()
            } else {
                Vec::new()
            };
            (answer, saves)
        };
        Some((answer, self.run_saves(saves)))
    }

    /// Handles an Agent's `request`, from the Agent pairing whose bearer token is `token`,
    /// through an [`AgentSession`] that records it in the audit log and asks the connected
    /// Approvers. It blocks on the Workspace, and on an Approver for up to a minute, so async
    /// callers run it on a blocking thread.
    pub fn handle_agent(
        &self,
        token: &str,
        request: AgentRequest,
    ) -> Result<AgentReply, AgentError> {
        let pairing = match self.token_owner(token) {
            TokenOwner::Pairing(pairing, PairingKind::Agent) => pairing,
            TokenOwner::Pairing(_, PairingKind::Gateway) | TokenOwner::Unknown => {
                return Err(AgentError::NotPaired);
            }
            TokenOwner::Locked => return Err(AgentError::Locked),
        };
        let audit: Arc<dyn AuditSink> = self.audit_log.clone();
        let approver: Arc<dyn Approver> = self.approvers.clone();
        AgentSession::new(pairing, audit)
            .with_approver(approver)
            .handle(self, request)
    }

    /// Whose `token` is: an Agent pairing's own, or an OAuth access token of a client that has
    /// an Agent pairing. An OAuth client whose pairing was revoked in the Vault loses its
    /// tokens here, once the host sees the change. An OAuth token can be told while the Vault
    /// is locked, as its hash is in the host's state; an expired one is refused even then, so
    /// its client refreshes it.
    pub fn token_owner(&self, token: &str) -> TokenOwner {
        if token.starts_with(ACCESS_TOKEN_PREFIX) {
            let Some(client) = self.oauth.client_with_access_token(token) else {
                return TokenOwner::Unknown;
            };
            return match self.agent_settings() {
                None => TokenOwner::Locked,
                Some(settings) => match settings.pairing_with_oauth_client(&client) {
                    Some(pairing) => TokenOwner::Pairing(pairing.id().clone(), pairing.kind()),
                    None => {
                        self.oauth.forget_client(&client);
                        TokenOwner::Unknown
                    }
                },
            };
        }
        match self.agent_settings() {
            None => TokenOwner::Locked,
            Some(settings) => settings
                .pairing_with_token(token)
                .map_or(TokenOwner::Unknown, |pairing| {
                    TokenOwner::Pairing(pairing.id().clone(), pairing.kind())
                }),
        }
    }

    /// A [`GatewaySession`] for the Gateway pairing whose token is `token`, recording in the
    /// audit log and asking the connected Approvers about resolves of Entries marked Always ask,
    /// which block for up to a minute. Any other token, an Agent pairing's included, is unauthorized; while the
    /// Vault is locked no token can be told, so it is locked. It blocks on the Workspace.
    pub fn gateway_session(&self, token: &str) -> Result<GatewaySession, GatewayError> {
        match self.token_owner(token) {
            TokenOwner::Pairing(pairing, PairingKind::Gateway) => {
                let audit: Arc<dyn AuditSink> = self.audit_log.clone();
                let approver: Arc<dyn Approver> = self.approvers.clone();
                Ok(GatewaySession::new(pairing, audit).with_approver(approver))
            }
            TokenOwner::Pairing(_, PairingKind::Agent) | TokenOwner::Unknown => {
                Err(GatewayError::Unauthorized)
            }
            TokenOwner::Locked => Err(GatewayError::Locked),
        }
    }

    /// The MCP clients paired by OAuth, and their tokens.
    pub fn oauth(&self) -> &OAuthServer {
        &self.oauth
    }

    /// Begins an OAuth client's consent, and shows it to every Approver.
    pub fn begin_consent(
        &self,
        request: AuthorizeRequest,
        issuer: &str,
        resource: &str,
    ) -> Result<BegunConsent, AuthorizeError> {
        self.withdraw_expired_consents();
        let begun = self.oauth.begin(request, issuer, resource)?;
        let (subgroups, paired_as) = self
            .with_vault(|workspace, vault| {
                let open = workspace.readable_vault(vault)?;
                let settings = AgentSettings::of(open.vault());
                let subgroups = settings
                    .agent_group()
                    .and_then(|group| open.vault().group(group))
                    .map(|group| {
                        group
                            .groups()
                            .iter()
                            .filter(|child| !hidden_group(open.vault(), &settings, child.id()))
                            .map(|child| child.name().to_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                let paired_as = settings
                    .pairing_with_oauth_client(&begun.client_id)
                    .map(|pairing| pairing.name().to_owned());
                Some((subgroups, paired_as))
            })
            .flatten()
            .unwrap_or_default();
        self.approvers.offer_consent(
            &begun.prompt,
            ConsentPrompt {
                client: begun.client_name.clone(),
                redirect: begun.redirect_host.clone(),
                subgroups,
                paired_as,
            },
            CONSENT_LIFETIME,
        );
        Ok(begun)
    }

    /// Answers the consent an Approver was shown as `prompt`: approving needs the code its
    /// page shows, and creates the Agent pairing the user chose.
    pub fn answer_consent(
        &self,
        prompt: &str,
        answer: ConsentAnswer,
    ) -> Result<Option<ApprovedConsent>, ConsentApprovalError> {
        if !answer.approve {
            self.oauth.deny(prompt)?;
            self.approvers.withdraw_consent(prompt);
            return Ok(None);
        }
        let consent = self.oauth.consent_for_prompt(prompt, &answer.code);
        if consent.is_err() && !self.oauth.is_waiting(prompt) {
            // Denied for too many wrong codes, or gone.
            self.approvers.withdraw_consent(prompt);
        }
        let choice = PairingChoice {
            name: answer.name,
            reads: answer.reads,
            can_create: answer.can_create,
        };
        self.approve_consent(&consent?, choice).map(Some)
    }

    /// Approves the consent whose page shows `code`, as `keefast-agent pairing approve` does.
    pub fn approve_consent_code(
        &self,
        code: &str,
        choice: PairingChoice,
    ) -> Result<ApprovedConsent, ConsentApprovalError> {
        self.withdraw_expired_consents();
        let consent = self.oauth.consent_with_code(code)?;
        self.approve_consent(&consent, choice)
    }

    /// Creates the Agent pairing for `consent`'s client, unless it has one, and approves it.
    fn approve_consent(
        &self,
        consent: &PendingConsent,
        choice: PairingChoice,
    ) -> Result<ApprovedConsent, ConsentApprovalError> {
        let (made, saved) = self
            .edit(|workspace, vault| {
                let settings = workspace
                    .agent_settings(vault)
                    .ok_or(ConsentApprovalError::Locked)?;
                if let Some(pairing) = settings.pairing_with_oauth_client(&consent.client_id) {
                    return Ok::<_, ConsentApprovalError>((pairing.name().to_owned(), true));
                }
                let agent_group = settings
                    .agent_group()
                    .ok_or(AgentSettingsError::NoAgentGroup)?;
                let open = workspace
                    .readable_vault(vault)
                    .ok_or(ConsentApprovalError::Locked)?;
                let reads = subgroups_named(open.vault(), agent_group, &choice.reads)
                    .map_err(ConsentApprovalError::NoSubgroup)?;
                if let Some(hidden) = reads
                    .iter()
                    .find(|group| hidden_group(open.vault(), &settings, **group))
                {
                    let path = group_path(open.vault(), *hidden).unwrap_or_default();
                    return Err(GroupPathError::HiddenFromAgents(path).into());
                }
                // Unnamed, it is named as the client calls itself.
                let name = match choice.name.trim() {
                    "" => consent.client_name.replace('/', "-"),
                    name => name.to_owned(),
                };
                let pairing = workspace.create_oauth_agent_pairing(
                    vault,
                    &name,
                    reads,
                    choice.can_create,
                    &consent.client_id,
                )?;
                Ok((pairing.name().to_owned(), false))
            })
            .ok_or(ConsentApprovalError::Locked)?;
        let (pairing, again) = made?;
        saved.map_err(ConsentApprovalError::Save)?;
        self.oauth.approve(&consent.prompt)?;
        self.approvers.withdraw_consent(&consent.prompt);
        Ok(ApprovedConsent {
            client: consent.client_name.clone(),
            pairing,
            again,
        })
    }

    /// Cancels the consent whose page is `page`, from the page; where to send the browser.
    pub fn cancel_consent(&self, page: &str) -> Option<String> {
        let (prompt, redirect) = self.oauth.cancel(page)?;
        self.approvers.withdraw_consent(&prompt);
        Some(redirect)
    }

    /// Answers a token request; a refresh is refused once the client's Agent pairing is gone
    /// from the Vault, which can't be told while it is locked.
    pub fn oauth_token(
        &self,
        request: TokenRequest,
        resource: &str,
    ) -> Result<IssuedTokens, TokenError> {
        let still_paired = |client: &str| {
            self.agent_settings()
                .map(|settings| settings.pairing_with_oauth_client(client).is_some())
        };
        self.oauth.token(request, resource, &still_paired)
    }

    /// Tells Approvers to dismiss consents nobody approved in time.
    pub fn withdraw_expired_consents(&self) {
        for prompt in self.oauth.expired_prompts() {
            self.approvers.withdraw_consent(&prompt);
        }
    }

    /// Whether tools on other machines may ask this host for an Agent pairing.
    pub fn takes_pairing_requests(&self) -> bool {
        self.takes_pairing_requests
    }

    /// Begins a pairing request from a tool on another machine (`keefast-agent connect`), from
    /// `source`, and shows it to every Approver. It is refused at once while the Vault is locked,
    /// or with no Approver online, as nobody could approve it. Nothing is logged of it until an
    /// Approver answers: a refused one is only counted (see [`UNANSWERED_SUMMARY_EVERY`]).
    pub fn request_pairing(
        &self,
        ask: &PairingRequestAsk,
        source: Option<std::net::IpAddr>,
    ) -> Result<BegunPairingRequest, PairingRequestError> {
        // A request that could never be taken is told so before anything of the host is looked
        // at, and isn't counted: it is no more a pairing request than a body that isn't JSON.
        ask.checked()?;
        self.sweep_pairing_requests();
        let refused = |error: PairingRequestError| {
            self.count_unanswered(1);
            error
        };
        // Checked before anything is kept, so a refused request leaves nothing behind.
        let shown = self
            .with_vault(|workspace, vault| {
                let open = workspace.readable_vault(vault)?;
                let settings = AgentSettings::of(open.vault());
                let groups = request_groups(open.vault());
                let hidden_groups = groups
                    .iter()
                    .filter(|group| {
                        GroupId::from_hex(&group.id)
                            .is_some_and(|id| settings.group_marked_hidden(id))
                    })
                    .map(|group| group.id.clone())
                    .collect();
                Some((
                    groups,
                    settings.agent_group().map(GroupId::to_hex),
                    hidden_groups,
                ))
            })
            .flatten();
        let Some((groups, agent_group, hidden_groups)) = shown else {
            return Err(refused(PairingRequestError::Locked));
        };
        if !self.approvers.is_connected() {
            return Err(refused(PairingRequestError::NoApprover));
        }
        let (begun, request) = self.pairing_requests.begin(ask, source).map_err(refused)?;
        self.approvers.offer_pairing_request(
            &begun.id,
            PairingRequestPrompt {
                tool: request.tool.id().to_owned(),
                tool_name: request.tool.name().to_owned(),
                name: request.name.clone(),
                source: request.source.map(|source| source.to_string()),
                groups,
                agent_group,
                hidden_groups,
            },
            self.pairing_requests.lifetime(),
        );
        Ok(begun)
    }

    /// Answers the pairing request an Approver called `approver` was shown as `id`. Approving
    /// takes the code its requester printed, as the user typed it: a wrong one grants nothing,
    /// and too many deny the request. It records what the Approver chose, in memory: the name,
    /// the Pairing scope, and whether it works unattended, with or without shells and
    /// interpreters. Nothing is made yet: the pairing is made once its requester takes the token
    /// and confirms it wrote it. The first answer wins; any other finds the request gone. Denying
    /// takes no code.
    pub fn answer_pairing_request(
        &self,
        id: &str,
        approver: &str,
        answer: &PairingRequestAnswer,
    ) -> Result<(), PairingAnswerError> {
        self.sweep_pairing_requests();
        if !answer.approve {
            let request = self
                .pairing_requests
                .deny(id)
                .ok_or(PairingAnswerError::Gone)?;
            self.approvers.withdraw(id);
            let mut record = self.request_record(AuditAction::PairingRequest, Some(&request));
            record.outcome = AuditOutcome::Denied;
            record.reason = Some("denied by an Approver".to_owned());
            record.approver = Some(approver.to_owned());
            self.audit_log.record(record);
            return Ok(());
        }
        let request = self
            .pairing_requests
            .waiting(id)
            .ok_or(PairingAnswerError::Gone)?;
        let scope = self
            .with_vault(|workspace, vault| approved_scope(workspace, vault, &answer.scope))
            .ok_or(PairingAnswerError::Locked)??;
        let approval = Approval {
            name: shown_name(&answer.name).unwrap_or_else(|| request.name.clone()),
            scope,
            unattended: answer.unattended,
            shells: answer.unattended && answer.shells,
            approver: approver.to_owned(),
        };
        let request = match self.pairing_requests.approve(id, &answer.code, approval) {
            Ok(request) => request,
            Err(ApproveError::Gone) => return Err(PairingAnswerError::Gone),
            Err(ApproveError::WrongCode) => return Err(PairingAnswerError::WrongCode),
            Err(ApproveError::Denied(request)) => {
                self.approvers.withdraw(id);
                let mut record = self.request_record(AuditAction::PairingRequest, Some(&request));
                record.outcome = AuditOutcome::Denied;
                record.reason = Some("denied: the code was typed wrong too many times".to_owned());
                record.approver = Some(approver.to_owned());
                self.audit_log.record(record);
                return Err(PairingAnswerError::TooManyWrongCodes);
            }
        };
        self.approvers.withdraw(id);
        let mut record = self.request_record(AuditAction::PairingRequest, Some(&request));
        record.reason = Some("approved by an Approver".to_owned());
        record.approver = Some(approver.to_owned());
        self.audit_log.record(record);
        Ok(())
    }

    /// Waits, up to `longest`, for the pairing request `id` to be answered, for the requester
    /// holding `verifier`; approved, a token is handed over now and never again. It blocks, so
    /// async callers run it on a blocking thread.
    pub fn wait_pairing_request(
        &self,
        id: &str,
        verifier: &str,
        longest: Duration,
    ) -> PairingRequestState {
        self.sweep_pairing_requests();
        let state = self.pairing_requests.wait(id, verifier, longest);
        // The wait may have seen the request expire: dismiss it.
        self.sweep_pairing_requests();
        state
    }

    /// The requester holding `verifier` wrote `token`, the token of the request `id`, into its
    /// tool's config: makes the Agent pairing with that token, as the Approver chose, never creating
    /// Entries. Safe to repeat. `replaced_hash`, the [`crate::token_hash`] of the token the
    /// config held before, names the Agent pairing of this host it belongs to, if one, which is
    /// left as it is.
    pub fn confirm_pairing_request(
        &self,
        id: &str,
        verifier: &str,
        token: &str,
        replaced_hash: Option<&str>,
    ) -> Result<ConfirmedPairing, PairingConfirmError> {
        self.sweep_pairing_requests();
        let (request, approval, credential) =
            match self.pairing_requests.confirm(id, verifier, token) {
                ConfirmStep::Make {
                    request,
                    approval,
                    credential,
                } => (request, approval, credential),
                ConfirmStep::Done(done) => return Ok(done),
                ConfirmStep::Busy => return Err(PairingConfirmError::Busy),
                ConfirmStep::Gone => return Err(PairingConfirmError::Gone),
            };
        let made = self.edit(|workspace, vault| {
            let pairing = make_requested_pairing(workspace, vault, &approval, credential)?;
            let replaced = replaced_hash.and_then(|hash| {
                let settings = workspace.agent_settings(vault)?;
                let held = settings.pairing_with_token_hash(hash)?;
                (held.kind() == PairingKind::Agent && held.id() != pairing.id())
                    .then(|| held.name().to_owned())
            });
            Ok::<_, PairingConfirmError>((pairing, replaced))
        });
        let (pairing, replaced) = match made {
            None => {
                self.pairing_requests.unconfirmed(id);
                return Err(PairingConfirmError::Locked);
            }
            Some((Err(error), _)) => {
                self.pairing_requests.unconfirmed(id);
                return Err(error);
            }
            Some((Ok(made), Err(error))) => {
                // Not saved: take it back now, in memory, so that no later save keeps a pairing
                // its requester was told failed. It may confirm again.
                let _ = self
                    .edit(|workspace, vault| workspace.revoke_agent_pairing(vault, made.0.id()));
                self.pairing_requests.unconfirmed(id);
                return Err(PairingConfirmError::Save(error));
            }
            Some((Ok(made), Ok(()))) => made,
        };
        let done = ConfirmedPairing {
            pairing: pairing.name().to_owned(),
            replaced,
        };
        self.pairing_requests.confirmed(id, done.clone());
        let mut record = self.request_record(AuditAction::Pair, Some(&request));
        record.pairing = pairing.name().to_owned();
        record.pairing_id = pairing.id().as_str().to_owned();
        record.approver = Some(approval.approver);
        self.audit_log.record(record);
        Ok(done)
    }

    /// Dismisses the pairing requests nobody answered in time, and counts them; forgets what
    /// nobody needs any longer. Nothing of a request is in the Vault before its requester
    /// confirms, so nothing is revoked.
    pub fn sweep_pairing_requests(&self) {
        let expired = self.pairing_requests.sweep();
        for request in &expired {
            self.approvers.withdraw(&request.id);
        }
        if expired.is_empty() {
            self.write_due_counts();
        } else {
            self.count_unanswered(expired.len());
        }
    }

    /// Writes how many pairing requests were refused at once or left unanswered since the last
    /// such record, if there were any and that record is [`UNANSWERED_SUMMARY_EVERY`] old. Any
    /// pairing request's activity does it; `serve` also does it every minute, so a count is
    /// written when the hour is up whatever happens on the host.
    pub fn write_due_counts(&self) {
        self.write_unanswered(false);
    }

    /// Writes what is counted now, however soon after the last record: what locking does, and
    /// `serve` as it stops, so a count isn't lost.
    pub fn write_counts(&self) {
        self.write_unanswered(true);
    }

    /// Counts `more` pairing requests refused at once or left unanswered, and writes the count
    /// if it is due: the first at once, then at most once per [`UNANSWERED_SUMMARY_EVERY`].
    fn count_unanswered(&self, more: usize) {
        self.unanswered
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .count += u64::try_from(more).unwrap_or(u64::MAX);
        self.write_unanswered(false);
    }

    fn write_unanswered(&self, whenever: bool) {
        let now = self.lock_inner().workspace.now().unix_seconds();
        let every = i64::try_from(UNANSWERED_SUMMARY_EVERY.as_secs()).unwrap_or(i64::MAX);
        let count = {
            let mut unanswered = self
                .unanswered
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let due = whenever
                || unanswered
                    .written
                    .is_none_or(|written| now.saturating_sub(written) >= every);
            if unanswered.count == 0 || !due {
                return;
            }
            unanswered.written = Some(now);
            std::mem::take(&mut unanswered.count)
        };
        let mut record = self.request_record(AuditAction::PairingRequest, None);
        record.outcome = AuditOutcome::Denied;
        record.reason = Some(format!(
            "{count} pairing request{} refused or left unanswered",
            if count == 1 { "" } else { "s" }
        ));
        self.audit_log.record(record);
    }

    /// A record of a pairing request, allowed until said otherwise, named as it asked.
    fn request_record(
        &self,
        action: AuditAction,
        request: Option<&PendingPairingRequest>,
    ) -> AuditRecord {
        let time = self.lock_inner().workspace.now().unix_seconds();
        AuditRecord {
            time,
            pairing: request
                .map(|request| request.name.clone())
                .unwrap_or_default(),
            pairing_id: String::new(),
            kind: PairingKind::Agent,
            action,
            entry: None,
            program: None,
            method: None,
            host: None,
            field: None,
            outcome: AuditOutcome::Allowed,
            reason: None,
            decided_by: None,
            claimed_for: None,
            tool: request.map(|request| request.tool.id().to_owned()),
            source: request
                .and_then(|request| request.source)
                .map(|source| source.to_string()),
            approver: None,
        }
    }

    /// The Approvers connected to this host, and the prompts waiting for them.
    pub fn approvers(&self) -> &Arc<ApproverHub> {
        &self.approvers
    }

    /// Who may connect as an Approver.
    pub fn approver_credentials(&self) -> &ApproverCredentials {
        &self.approver_credentials
    }

    /// Unpairs the Approver called `name` and cuts off its open prompt streams at once, so it
    /// is neither shown nor counted on for another prompt.
    pub fn revoke_approver(&self, name: &str) -> Result<(), crate::approver::ApproverPairingError> {
        self.approver_credentials.unpair(name)?;
        self.approvers.disconnect(name);
        Ok(())
    }

    /// The audit log's latest `limit` records, oldest first.
    pub fn audit_records(&self, limit: usize) -> std::io::Result<Vec<AuditRecord>> {
        self.audit_log.read(limit)
    }

    /// The served Vault's Agent settings, if it is unlocked.
    pub fn agent_settings(&self) -> Option<AgentSettings> {
        self.with_vault(|workspace, id| {
            AgentSettings::of(workspace.readable_vault(id).expect("unlocked").vault())
        })
    }

    fn lock_inner(&self) -> MutexGuard<'_, Inner> {
        // A thread that panicked holding the Workspace leaves it as consistent as any edit
        // does: every Workspace call either completes or changes nothing.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Runs saves off the Workspace lock, one after the other, then those asked for meanwhile.
    fn run_saves(&self, mut saves: Vec<PendingSave>) -> Result<(), String> {
        let mut outcome = Ok(());
        while !saves.is_empty() {
            let mut migrated = Vec::new();
            for save in saves {
                let finished = save.run();
                let mut inner = self.lock_inner();
                if let Err(error) = inner.workspace.finish_save(finished) {
                    outcome = Err(format!("the Vault couldn't be saved: {error}"));
                }
                // The save may have Merged in always allow from an older keefast's copy.
                migrated.extend(inner.migrate_always_allow());
            }
            // A migration's save runs even after a failed one: it was begun, and the migration
            // is done, so it isn't begun again.
            if outcome.is_ok() {
                migrated.extend(self.lock_inner().workspace.begin_autosaves());
            }
            saves = migrated;
        }
        outcome
    }

    /// Merges changes made to a local Vault file elsewhere, once they settle.
    fn watch_vault_file(self: &Arc<Self>) {
        let (changes, changed) = mpsc::channel();
        self.lock_inner().workspace.watch_vault_files(move |vault| {
            let _ = changes.send(vault);
        });
        let host = Arc::downgrade(self);
        thread::spawn(move || {
            // Ends once the host, and with it the Workspace holding `changes`, is gone.
            while let Some(vaults) = settled_vault_file_changes(&changed) {
                let Some(host) = host.upgrade() else { return };
                let saves = {
                    let mut inner = host.lock_inner();
                    for vault in vaults {
                        inner.workspace.vault_file_changed(vault);
                    }
                    inner.workspace.begin_autosaves()
                };
                report(host.run_saves(saves));
            }
        });
    }

    /// Checks a Dropbox Vault file for changes made elsewhere whenever one is due.
    fn sync_online_vault(self: &Arc<Self>) {
        let host: Weak<Self> = Arc::downgrade(self);
        thread::spawn(move || {
            loop {
                let Some(wait) = host
                    .upgrade()
                    .map(|host| host.lock_inner().workspace.sync_wait())
                else {
                    return;
                };
                thread::sleep(wait);
                let Some(host) = host.upgrade() else { return };
                let syncs = {
                    let mut inner = host.lock_inner();
                    if inner.workspace.sync_in() != Some(Duration::ZERO) {
                        continue;
                    }
                    inner.workspace.begin_syncs()
                };
                report(host.run_saves(syncs));
            }
        });
    }
}

impl crate::ServesAgents for HeadlessHost {
    fn handle_agent(&self, token: &str, request: AgentRequest) -> Result<AgentReply, AgentError> {
        HeadlessHost::handle_agent(self, token, request)
    }
}

/// An [`AgentSession`] reaches the served Vault through the host's lock, and its changes are
/// saved at once.
impl VaultAccess for HeadlessHost {
    fn read<T>(&self, f: impl FnOnce(&Workspace, VaultId) -> T) -> Option<T> {
        self.with_vault(|workspace, vault| f(workspace, vault))
    }

    fn edit<T>(&self, f: impl FnOnce(&mut Workspace, VaultId) -> T) -> Option<T> {
        let (answer, saved) = HeadlessHost::edit(self, f)?;
        report(saved);
        Some(answer)
    }
}

impl Inner {
    /// Migrates the served Vault's Default agent policy of always allow to Standing approvals,
    /// if it has one, and begins saving the change. Nothing to save if the Vault is locked, or
    /// if a save is running: the save asked for then follows it.
    fn migrate_always_allow(&mut self) -> Vec<PendingSave> {
        let Some(id) = self.unlocked() else {
            return Vec::new();
        };
        match self.workspace.migrate_always_allow(id) {
            Ok(true) => self.workspace.begin_save(id).ok().into_iter().collect(),
            Ok(false) | Err(_) => Vec::new(),
        }
    }

    /// The served Vault, if it is unlocked and not waiting to lock.
    fn unlocked(&self) -> Option<VaultId> {
        let id = self.vault?;
        self.workspace.readable_vault(id).map(|open| open.id())
    }

    /// The served Vault, if it is waiting to lock until its unsaved changes are saved.
    fn locking(&self) -> Option<VaultId> {
        let id = self.vault?;
        self.workspace
            .vault(id)
            .filter(|open| open.is_locking())
            .map(|open| open.id())
    }
}

/// The subgroups of `agent_group` called `names`, or the first name none is called.
pub fn subgroups_named(
    vault: &Vault,
    agent_group: GroupId,
    names: &[String],
) -> Result<Vec<GroupId>, String> {
    let subgroups = vault
        .group(agent_group)
        .map(|group| group.groups().to_vec())
        .unwrap_or_default();
    names
        .iter()
        .map(|name| {
            subgroups
                .iter()
                .find(|group| group.name() == name)
                .map(|group| group.id())
                .ok_or_else(|| name.clone())
        })
        .collect()
}

/// The Groups of `vault` a Pairing scope can hold, in tree order from the root Group: every
/// Group outside the Recycle Bin.
fn request_groups(vault: &Vault) -> Vec<RequestGroup> {
    fn walk(
        vault: &Vault,
        group: &keefast_core::Group,
        path: &str,
        depth: u32,
        out: &mut Vec<RequestGroup>,
    ) {
        if vault.recycle_bin() == Some(group.id()) {
            return;
        }
        out.push(RequestGroup {
            id: group.id().to_hex(),
            name: group.name().to_owned(),
            path: path.to_owned(),
            depth,
        });
        for child in group.groups() {
            let child_path = match path {
                "" => child.name().to_owned(),
                _ => format!("{path}/{}", child.name()),
            };
            walk(vault, child, &child_path, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    walk(vault, vault.root(), "", 0, &mut out);
    out
}

/// The Groups `scope`, by UUID in hex, as an Approver chose them for a pairing request's
/// Pairing scope: each must be a Group of the Vault outside the Recycle Bin and not Hidden from
/// Agents, as `pairing add` and an OAuth consent refuse one, and the Vault must have an Agent
/// group for the pairing's own subgroup.
fn approved_scope(
    workspace: &Workspace,
    vault: VaultId,
    scope: &[String],
) -> Result<Vec<GroupId>, PairingAnswerError> {
    let open = workspace
        .readable_vault(vault)
        .ok_or(PairingAnswerError::Locked)?;
    let settings = AgentSettings::of(open.vault());
    if settings.agent_group().is_none() {
        return Err(PairingAnswerError::NoAgentGroup);
    }
    let groups = request_groups(open.vault());
    scope
        .iter()
        .map(|id| {
            let group = groups
                .iter()
                .find(|group| group.id.eq_ignore_ascii_case(id.trim()))
                .ok_or_else(|| PairingAnswerError::NoGroup(shown_name(id).unwrap_or_default()))?;
            let found = GroupId::from_hex(&group.id)
                .ok_or_else(|| PairingAnswerError::NoGroup(shown_name(id).unwrap_or_default()))?;
            if hidden_group(open.vault(), &settings, found) {
                let path = match group.path.as_str() {
                    "" => crate::WHOLE_VAULT,
                    path => path,
                };
                return Err(PairingAnswerError::HiddenGroup(path.to_owned()));
            }
            Ok(found)
        })
        .collect()
}

/// Makes the Agent pairing an Approver approved, with `credential`, the token its requester
/// holds; on any failure, nothing is left of it. Its name is the one approved, made unique. The
/// Groups of its scope are checked again, as one may have gone since.
fn make_requested_pairing(
    workspace: &mut Workspace,
    vault: VaultId,
    approval: &Approval,
    credential: crate::AgentCredential,
) -> Result<crate::AgentPairing, PairingConfirmError> {
    let settings = workspace
        .agent_settings(vault)
        .ok_or(PairingConfirmError::Locked)?;
    let open = workspace
        .readable_vault(vault)
        .ok_or(PairingConfirmError::Locked)?;
    let groups = request_groups(open.vault());
    if approval
        .scope
        .iter()
        .any(|group| !groups.iter().any(|known| known.id == group.to_hex()))
    {
        return Err(PairingConfirmError::NoGroup);
    }
    let name = free_name(&settings, &approval.name);
    // A pairing made by Connect never creates Entries (ADR 0016 "Narrow by default").
    let pairing = workspace.create_agent_pairing_with(
        vault,
        &name,
        approval.scope.clone(),
        false,
        credential,
    )?;
    if approval.unattended {
        // What Unattended covers is one rule, the desktop's Connect's and the migration's too.
        let groups = {
            let settings = workspace
                .agent_settings(vault)
                .ok_or(PairingConfirmError::Locked)?;
            let open = workspace
                .readable_vault(vault)
                .ok_or(PairingConfirmError::Locked)?;
            crate::unattended_scope(open.vault(), &settings, &pairing)
        };
        for group in groups {
            let given = workspace.set_standing_approval(
                vault,
                pairing.id(),
                StandingApproval {
                    group,
                    ends_at: None,
                    shells: approval.shells,
                },
            );
            if let Err(error) = given {
                let _ = workspace.revoke_agent_pairing(vault, pairing.id());
                return Err(error.into());
            }
        }
    }
    Ok(pairing)
}

/// The first of `name`, `name 2`, `name 3`… no pairing of the Vault has.
fn free_name(settings: &AgentSettings, name: &str) -> String {
    let taken = |candidate: &str| {
        settings
            .pairings()
            .iter()
            .any(|pairing| pairing.name() == candidate)
    };
    if !taken(name) {
        return name.to_owned();
    }
    (2..)
        .map(|n| format!("{name} {n}"))
        .find(|candidate| !taken(candidate))
        .expect("some number is free")
}

/// A Headless host has no clipboard: locking has nothing to clear from one.
struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read_text(&self) -> Option<String> {
        None
    }

    fn write_text(&mut self, _text: &str, _sensitive: bool) {}

    fn clear(&mut self) {}
}

/// The Vault file as the operator named it: a path, or `dropbox:` and a Dropbox path.
pub fn describe(location: &VaultLocation) -> String {
    match location {
        VaultLocation::Local(path) => path.display().to_string(),
        VaultLocation::Dropbox(path) => format!("dropbox:{path}"),
    }
}

/// The Vault file the operator named: `dropbox:` and a path in their Dropbox, or else a path
/// on this machine.
pub fn parse_location(vault: &str) -> VaultLocation {
    match vault.strip_prefix("dropbox:") {
        Some(path) => VaultLocation::Dropbox(path.to_owned()),
        None => VaultLocation::Local(PathBuf::from(vault)),
    }
}

/// Background saves and Merges have nobody to tell but the service log.
fn report(outcome: Result<(), String>) {
    if let Err(error) = outcome {
        eprintln!("keefast-agent: {error}");
    }
}
