//! `AgentSession`: one Agent pairing's requests, handled against a Workspace (ADR 0012, spec
//! "Implementation Decisions").
//!
//! It is the single entry point for Agents, shaped like the workspace's `BrowserSession`:
//! every host, whether the Headless host's MCP endpoint, the desktop app's in-app relay or the
//! endpoints `keefast-agent run` calls, translates its transport into [`AgentRequest`]s and
//! [`AgentReply`]s and back, so what a pairing may see and do is decided here, once.
//!
//! An Agent sees only the Entries in its pairing's own subgroup of the Agent group and in the
//! Groups it was given, anywhere in the Vault and up to the whole Vault, with their subgroups,
//! never the Recycle Bin's and never one Hidden from Agents: its [`PairingScope`] (ADR 0016),
//! which a Gateway pairing's session shares. It never sees an Entry's notes:
//! they are where prompt injection would hide, and they often hold secrets themselves. Each
//! request reads the pairing afresh from the Vault, so revoking one takes effect at once.
//!
//! A use (`keefast-agent run`) names its secrets by Secret reference, and each Entry it uses is
//! decided by the one decision Agent and Gateway pairings share ([`crate::decision`]): Always
//! ask, then the Agent access decisions for the pairing, the Entry and the program, then the
//! Default agent policy. When the Entry is marked Always ask, when neither of the others
//! answers, or when the program is a shell or interpreter, the session's [`Approver`] is asked,
//! without holding the Workspace, for up to a minute; with nobody to ask, the use is refused at
//! once, saying how to allow it ahead of time in the desktop app where that can be done, and with
//! [`MAX_WAITING_PROMPTS`] of the pairing's prompts already waiting, it is refused at once too,
//! asking nobody, so that one pairing can't flood the user with prompts or hold its host's
//! threads. Every
//! list and use goes to the audit log, with the rule that decided it and never with a value.
//!
//! A pairing with the create right also writes, only directly in its own subgroup: see
//! [`writes`].

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Arc;

use keefast_core::{Entry, EntryId, Vault};
use keefast_workspace::{VaultId, Workspace};
use secrecy::ExposeSecret;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::approver::{
    APPROVAL_TIMEOUT, AgentPrompt, Approval, Approver, Ask, Asked, CallOff, MAX_WAITING_PROMPTS,
    NoApprover,
};
use crate::audit::{AuditAction, AuditEntry, AuditOutcome, AuditRecord, AuditSink, DecidingRule};
use crate::decision::{self, Decision, Verdict};
use crate::hosts::{Allowed, allows, is_private_address, url_host};
use crate::http::{
    Hop, HttpRequest, HttpResponse, HttpTransport, MAX_REDIRECTS, MAX_REQUEST_BODY,
    NetworkTransport, Template, basic_auth, body_text, expand, is_redirect, percent_encode,
};
use crate::programs::{is_shell_or_interpreter, program_name};
use crate::run::Redactor;
use crate::scope::{PairingScope, ReferenceError, ScopeError};
pub use writes::{CreateEntry, StoreSecret, WrittenEntry};

mod writes;

use crate::{
    AgentDecision, AgentPairing, AgentPairingId, AgentSettings, AgentSettingsExt, AgentUse,
    DefaultAgentPolicy, PairingKind,
};

/// What an Agent asks of keefast. It travels as JSON between `keefast-agent` and the desktop
/// app (see [`crate::local`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRequest {
    /// The secrets the pairing can read, without their values.
    ListSecrets,
    /// The values of secrets, for `keefast-agent run` to put in a program's environment.
    UseSecrets(UseSecrets),
    /// An HTTP request keefast sends with secrets put in, to their Entries' allowed hosts.
    Http(HttpRequest),
    /// A new Entry in the pairing's own subgroup, perhaps with a password keefast generates.
    CreateEntry(CreateEntry),
    /// A value for one field of an Entry in the pairing's own subgroup, for `keefast-agent
    /// store`, which creates the Entry if needed.
    Store(StoreSecret),
    /// The value a Secret reference names, handed to the Agent and so to the model behind it:
    /// only for Entries marked "Agents may reveal", and only when the user allows it, each time.
    Reveal(String),
}

/// What `keefast-agent run` asks for: the values `references` name, to run `command` with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UseSecrets {
    /// Secret references, such as `Dev/GitHub/token#password`.
    pub references: Vec<String>,
    /// The program and its arguments, whole, as the Agent will run them.
    pub command: Vec<String>,
}

/// keefast's answer to an [`AgentRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentReply {
    Secrets(Vec<SecretListing>),
    /// One value per reference asked for, in the same order.
    Values(Vec<SecretValue>),
    /// What an `http_request` got back, its secrets redacted.
    Http(HttpResponse),
    /// The Entry a `create_entry` or `store` wrote.
    Written(WrittenEntry),
}

impl AgentReply {
    /// The secrets listed in reply to [`AgentRequest::ListSecrets`]; empty for another reply.
    pub fn into_secrets(self) -> Vec<SecretListing> {
        match self {
            Self::Secrets(secrets) => secrets,
            _ => Vec::new(),
        }
    }

    /// The values in reply to [`AgentRequest::UseSecrets`]; empty for another reply.
    pub fn into_values(self) -> Vec<SecretValue> {
        match self {
            Self::Values(values) => values,
            _ => Vec::new(),
        }
    }

    /// The Entry written in reply to [`AgentRequest::CreateEntry`] or [`AgentRequest::Store`].
    pub fn into_written(self) -> Option<WrittenEntry> {
        match self {
            Self::Written(written) => Some(written),
            _ => None,
        }
    }

    /// The response in reply to [`AgentRequest::Http`].
    pub fn into_http(self) -> Option<HttpResponse> {
        match self {
            Self::Http(response) => Some(response),
            _ => None,
        }
    }
}

/// A secret's value, and the Secret reference it was asked for by. Its `Debug` hides the value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretValue {
    pub reference: String,
    value: Zeroizing<String>,
}

impl SecretValue {
    pub fn new(reference: String, value: Zeroizing<String>) -> Self {
        Self { reference, value }
    }

    pub fn value(&self) -> &str {
        &self.value
    }
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretValue")
            .field("reference", &self.reference)
            .finish_non_exhaustive()
    }
}

/// Why an Agent's request was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentError {
    #[error("keefast is locked: ask the user to unlock it, then try again. Agents can't unlock it")]
    Locked,
    #[error(
        "this Agent pairing was revoked or doesn't exist: ask the user to pair this Agent again"
    )]
    NotPaired,
    #[error(
        "no secret this Agent pairing can read matches {0}: list_secrets shows the ones it can"
    )]
    UnknownReference(String),
    #[error("{0} matches more than one Entry: name it by the Entry's UUID instead")]
    AmbiguousReference(String),
    #[error("the Entry {0} names has no such field: list_secrets shows its fields")]
    UnknownField(String),
    #[error("{0} names no field: end it with # and a field, such as #password")]
    NoField(String),
    #[error("no program to run was given")]
    NoProgram,
    #[error("{}", not_allowed(reference, program, *shell))]
    NotAllowed {
        reference: String,
        program: String,
        /// Whether `program` is a shell or an interpreter, whose answer is never remembered.
        #[serde(default)]
        shell: bool,
    },
    #[error(
        "the user marked the Entry {reference} names Always ask, so each use with {program} needs \
         their say, and there is no Approver to ask them now: ask them to open keefast on their \
         desktop, paired with this host as an Approver, then try again"
    )]
    AlwaysAskWithNoApprover { reference: String, program: String },
    #[error(
        "the user didn't answer within 60 seconds whether this Agent pairing may use {reference} \
         with {program}, so it was denied: ask them to watch for keefast's prompt, then try again"
    )]
    Unanswered { reference: String, program: String },
    #[error("the user doesn't allow this Agent pairing to use {reference} with {program}")]
    Denied { reference: String, program: String },
    /// A use, a reveal or a write that would ask the user, refused at once because
    /// [`MAX_WAITING_PROMPTS`](crate::MAX_WAITING_PROMPTS) of the pairing's prompts already wait:
    /// nobody was shown it, and it may work later.
    #[error(
        "too many of this Agent pairing's prompts already wait for the user's answer, so keefast \
         didn't ask them about {0}: try again later, once they have answered"
    )]
    TooManyWaiting(String),
    #[error(
        "what let this Agent pairing use {reference} with {program} without asking, a Standing \
         approval or a remembered answer, ended or was removed while keefast asked the user about \
         another secret, so it handed out nothing: try again, and keefast will decide it afresh"
    )]
    NoLongerAllowed { reference: String, program: String },
    #[error(
        "http_request sends a secret: put {{{{secret:<Secret reference>}}}} in its URL's path or \
         query, a header, the body or basic auth. For a request without one, use another tool"
    )]
    NoSecret,
    #[error("keefast won't send this request: {0}")]
    BadHttpRequest(String),
    #[error(
        "{host} isn't one of the hosts the Entry {reference} names may be sent to: ask the user \
         to add it in keefast's Entry editor, under Agents, if it should be"
    )]
    HostNotAllowed { reference: String, host: String },
    #[error(
        "the server redirected the request to {host}, which isn't one of the hosts the Entry \
         {reference} names may be sent to, so keefast stopped before sending it there"
    )]
    RedirectNotAllowed { reference: String, host: String },
    #[error(
        "{host} is at {address}, a private, loopback or link-local address, which keefast sends \
         secrets to only for a host the Entry's allowed hosts name exactly"
    )]
    PrivateAddress { host: String, address: String },
    #[error("the request was redirected more than {0} times")]
    TooManyRedirects(usize),
    #[error("the request failed: {0}")]
    HttpFailed(String),
    #[error(
        "this Agent pairing may not create or change Entries: ask the user to allow it to create \
         Entries in keefast's Vault settings, under Agents"
    )]
    NoCreateRight,
    #[error(
        "{0} is outside this Agent pairing's own subgroup: it creates and changes Entries only \
         directly in its own subgroup, whose path list_secrets shows, unless the user lets it \
         write in its scope in keefast's Vault settings, under Agents"
    )]
    NotOwnEntry(String),
    #[error(
        "no Group this Agent pairing reaches is at {0}: name a Group by its path from the \
         Vault's root group, as the paths list_secrets shows begin, or by its UUID"
    )]
    UnknownGroup(String),
    #[error("more than one Group this Agent pairing reaches is at {0}: name it by its UUID")]
    AmbiguousGroup(String),
    #[error("the user doesn't allow this Agent pairing to write {0}, so nothing was written")]
    WriteDenied(String),
    #[error(
        "the user didn't answer within 60 seconds whether this Agent pairing may write {0}, so \
         nothing was written: ask them to watch for keefast's prompt, then try again"
    )]
    WriteUnanswered(String),
    #[error("{}", write_needs_approver(reference, *always_ask, *drops_history))]
    WriteNeedsApprover {
        reference: String,
        /// Whether it asks because the Entry is marked Always ask, which nothing allows ahead
        /// of time.
        #[serde(default)]
        always_ask: bool,
        /// Whether it asks because it would push a version out of the Entry's history, which
        /// nothing allows ahead of time.
        #[serde(default)]
        drops_history: bool,
    },
    #[error(
        "the Vault changed while keefast asked the user about writing {0}, so nothing was \
         written: try again, and keefast will decide it afresh"
    )]
    ChangedWhileAsked(String),
    #[error(
        "{0} is already an Entry: set a field on it with keefast-agent store, or choose another \
         title"
    )]
    EntryExists(String),
    #[error("keefast won't write this Entry: {0}")]
    BadEntry(String),
    #[error(
        "the Entry {0} names isn't marked \"Agents may reveal\", so its values never reach the \
         model: use the secret without seeing it, with keefast-agent run or http_request"
    )]
    NotRevealable(String),
    #[error(
        "revealing {0} needs the user's say each time, and there is no Approver to ask them now: \
         ask them to open keefast on their desktop, paired with this host as an Approver, then \
         try again"
    )]
    NoApproverToReveal(String),
    #[error(
        "keefast-agent and the keefast desktop app don't understand each other ({0}): update \
         both to the same version"
    )]
    Mismatch(String),
}

/// Why a pairing that needs a new subgroup (#270) writes nothing in its own subgroup, as the
/// audit log and the host's log say it.
pub(crate) const NEEDS_NEW_SUBGROUP: &str = "the pairing needs a new subgroup in Vault settings \
     → Agents: an earlier pairing holds the Group it was made with";

/// Why the audit log says a use or a write refused as [`AgentError::TooManyWaiting`] was refused.
const NOT_ASKED: &str = "not asked: too many of the pairing's prompts were waiting for an answer";

/// What [`AgentError::NotAllowed`] tells the Agent: where the user can allow the use ahead of
/// time, which for a shell or an interpreter is only a Standing approval with its shells box.
fn not_allowed(reference: &str, program: &str, shell: bool) -> String {
    if shell {
        format!(
            "{program} is a shell or an interpreter, which can run anything, so the user is asked \
             each time it uses {reference}, and there is no Approver to ask them now: only a \
             Standing approval on its Group with \"also shells and interpreters\" ticked lets it \
             run unasked. Ask them to open keefast on their desktop, paired with this host as an \
             Approver, or to give this pairing such a Standing approval, then try again"
        )
    } else {
        format!(
            "the user hasn't allowed this Agent pairing to use {reference} with {program}, and \
             there is no Approver to ask them now: ask them to open keefast on their desktop, \
             paired with this host as an Approver, to allow it in keefast's Entry editor, under \
             Agents, or to give this pairing a Standing approval on its Group, to work \
             unattended, then try again"
        )
    }
}

/// What [`AgentError::WriteNeedsApprover`] tells the Agent: where the user can allow such a write
/// ahead of time, if they can.
fn write_needs_approver(reference: &str, always_ask: bool, drops_history: bool) -> String {
    if drops_history && !always_ask {
        format!(
            "writing {reference} would push the oldest version of the Entry out of its history, \
             which needs the user's say each time, and there is no Approver to ask them now: ask \
             them to open keefast on their desktop, paired with this host as an Approver, then \
             try again"
        )
    } else if always_ask {
        format!(
            "the user marked the Entry {reference} names Always ask, so each write to it needs \
             their say, and there is no Approver to ask them now: ask them to open keefast on \
             their desktop, paired with this host as an Approver, then try again"
        )
    } else {
        format!(
            "writing {reference}, outside this Agent pairing's own subgroup, needs the user's \
             say, and there is no Approver to ask them now: ask them to open keefast on their \
             desktop, paired with this host as an Approver, or to give this pairing a Standing \
             approval on its Group, to write there unattended, then try again"
        )
    }
}

impl From<ScopeError> for AgentError {
    fn from(error: ScopeError) -> Self {
        match error {
            ScopeError::Locked => Self::Locked,
            ScopeError::NotPaired => Self::NotPaired,
        }
    }
}

impl From<ReferenceError> for AgentError {
    fn from(error: ReferenceError) -> Self {
        match error {
            ReferenceError::NoField(reference) => Self::NoField(reference),
            ReferenceError::Unknown(reference) => Self::UnknownReference(reference),
            ReferenceError::Ambiguous(reference) => Self::AmbiguousReference(reference),
            ReferenceError::UnknownField(reference) => Self::UnknownField(reference),
        }
    }
}

/// A secret as an Agent sees it in a list: what helps it pick the right one, and how to name
/// it, but never a value or any part of one, and never the Entry's notes. All of it is text the
/// Agent didn't write, which hosts mark as untrusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretListing {
    pub title: String,
    pub username: String,
    pub url: String,
    pub tags: Vec<String>,
    /// The names of the Entry's fields a Secret reference can end in: `password`, `username`
    /// and `url` when they aren't empty, then its custom fields.
    pub fields: Vec<String>,
    pub reference: SecretReference,
}

/// The two ways an Agent can name an Entry in a Secret reference, before `#<field>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretReference {
    /// The Entry's UUID in hex: never ambiguous, and stable across renames.
    pub uuid: String,
    /// Its Groups below the Vault's root Group and its title, joined by `/`: readable, but it
    /// may match more than one Entry.
    pub path: String,
}

/// Where a session reaches the Vault it serves. Each call holds the Workspace only while it
/// runs, so that the session can let go of it while an Approver is asked: a host keeps
/// serving, and its Vault keeps syncing, while the user decides.
pub trait VaultAccess {
    /// Runs `f` on the Workspace and the Vault, if it is unlocked; `None` if it is locked.
    fn read<T>(&self, f: impl FnOnce(&Workspace, VaultId) -> T) -> Option<T>;
    /// As [`Self::read`], for a change to the Vault, which the host saves after.
    fn edit<T>(&self, f: impl FnOnce(&mut Workspace, VaultId) -> T) -> Option<T>;
}

/// Whatever answers Agents' requests by their Agent pairing's token: a Headless host, the
/// desktop app, or `keefast-agent`'s connection to the desktop app, for the MCP tools to call.
/// It blocks on the Workspace and on prompts, so async callers run it on a blocking thread.
pub trait ServesAgents: Send + Sync + 'static {
    fn handle_agent(&self, token: &str, request: AgentRequest) -> Result<AgentReply, AgentError>;
}

/// One Agent pairing's requests.
#[derive(Clone)]
pub struct AgentSession {
    pairing: AgentPairingId,
    audit: Arc<dyn AuditSink>,
    approver: Arc<dyn Approver>,
    transport: Arc<dyn HttpTransport>,
}

/// What a use is for: the program `keefast-agent run` starts, the host an `http_request`
/// goes to, with its method, or a reveal of one field to the Agent itself.
enum UseFor<'a> {
    Program(&'a str),
    Http { method: &'a str, host: &'a str },
    Reveal { field: &'a str },
}

/// What a reveal is called where a program or host would be named: in its prompt, and in what
/// the Agent is told when it is refused.
const REVEAL: &str = "reveal_secret";

impl UseFor<'_> {
    /// The program or host, as the Agent is told it.
    fn name(&self) -> &str {
        match self {
            Self::Program(program) => program,
            Self::Http { host, .. } => host,
            Self::Reveal { .. } => REVEAL,
        }
    }

    /// What an answer to this use is remembered for; a reveal's never is.
    fn agent_use(&self) -> Option<AgentUse> {
        match self {
            Self::Program(program) => Some(AgentUse::Program((*program).to_owned())),
            Self::Http { host, .. } => Some(AgentUse::Host((*host).to_owned())),
            Self::Reveal { .. } => None,
        }
    }

    fn action(&self) -> AuditAction {
        match self {
            Self::Program(_) => AuditAction::Use,
            Self::Http { .. } => AuditAction::HttpRequest,
            Self::Reveal { .. } => AuditAction::Reveal,
        }
    }

    /// `record`, as a record of this use.
    fn audited(&self, mut record: AuditRecord) -> AuditRecord {
        record.action = self.action();
        match self {
            Self::Program(program) => {
                record.program = Some((*program).to_owned());
            }
            Self::Http { method, host } => {
                record.method = Some((*method).to_owned());
                record.host = Some((*host).to_owned());
            }
            Self::Reveal { field } => {
                record.field = Some((*field).to_owned());
            }
        }
        record
    }
}

/// An Entry a use or an `http_request` uses a secret of.
struct UsedEntry {
    id: EntryId,
    uuid: String,
    title: String,
    /// The first Secret reference the request names it by.
    reference: String,
    /// The hosts an `http_request` may send its secrets to; a `run` doesn't read them.
    allowed_hosts: Vec<String>,
}

impl UsedEntry {
    fn of(entry: &Entry, reference: &str) -> Self {
        Self {
            id: entry.id(),
            uuid: entry.id().to_hex(),
            title: entry.title().to_owned(),
            reference: reference.to_owned(),
            allowed_hosts: Vec::new(),
        }
    }
}

/// An `http_request` with its placeholders filled in, from one look at the Vault.
struct Prepared {
    url: url::Url,
    host: String,
    headers: Vec<(String, Zeroizing<String>)>,
    body: Option<Zeroizing<Vec<u8>>>,
    /// Everything to redact from what comes back: the values, and the forms they were sent in.
    secrets: Vec<Zeroizing<Vec<u8>>>,
    used: Vec<UsedEntry>,
}

/// An Entry a use needs the Approver's answer for, as the first look at the Vault found it.
struct Asking {
    prompt: AgentPrompt,
    entry: EntryId,
    /// The rule the answer is logged under.
    by: DecidingRule,
}

impl AgentSession {
    /// A session for the Agent pairing `pairing`, recording what it does in `audit`, with
    /// nobody to ask: a use that would ask is denied until [`Self::with_approver`] gives one.
    pub fn new(pairing: AgentPairingId, audit: Arc<dyn AuditSink>) -> Self {
        Self {
            pairing,
            audit,
            approver: Arc::new(NoApprover),
            transport: Arc::new(NetworkTransport),
        }
    }

    /// Sends `http_request`s through `transport` rather than the network.
    pub fn with_transport(mut self, transport: Arc<dyn HttpTransport>) -> Self {
        self.transport = transport;
        self
    }

    /// Asks `approver` about uses no decision or policy answers.
    pub fn with_approver(mut self, approver: Arc<dyn Approver>) -> Self {
        self.approver = approver;
        self
    }

    pub fn pairing(&self) -> &AgentPairingId {
        &self.pairing
    }

    /// Asks the Approver `prompt` for this pairing: `None`, and nobody asked, when
    /// [`MAX_WAITING_PROMPTS`] of its prompts already wait, so that one pairing can neither flood
    /// the user with prompts nor hold every thread of the host that serves it.
    fn ask_approver(&self, prompt: &AgentPrompt) -> Option<Approval> {
        let asked = self.approver.ask_as(&Ask {
            prompt,
            asker: self.pairing.as_str(),
            waiting_at_most: MAX_WAITING_PROMPTS,
            wait: APPROVAL_TIMEOUT,
            // An Agent's prompt waits out its minute even if the Agent goes away meanwhile.
            call_off: &CallOff::new(),
        });
        match asked {
            Asked::Answered(approval) => Some(approval),
            Asked::TooManyWaiting => None,
            // Never called off, so never withdrawn.
            Asked::Withdrawn => Some(Approval::Unanswered),
        }
    }

    /// Handles `request` against the Vault `vault` reaches. It never notes activity: Agents
    /// don't keep a Vault from locking when its user is idle. A use that needs the user's say
    /// blocks until the Approver answers.
    pub fn handle(
        &self,
        vault: &impl VaultAccess,
        request: AgentRequest,
    ) -> Result<AgentReply, AgentError> {
        match request {
            AgentRequest::ListSecrets => vault
                .read(|workspace, id| self.list_secrets(workspace, id))
                .unwrap_or(Err(AgentError::Locked)),
            AgentRequest::UseSecrets(request) => self.use_secrets(vault, request),
            AgentRequest::Http(request) => self.http_request(vault, request),
            AgentRequest::CreateEntry(request) => self.create_entry(vault, request),
            AgentRequest::Store(request) => self.store(vault, request),
            AgentRequest::Reveal(reference) => self.reveal(vault, reference),
        }
    }

    fn list_secrets(&self, workspace: &Workspace, id: VaultId) -> Result<AgentReply, AgentError> {
        let scope = PairingScope::open(workspace, id, &self.pairing, PairingKind::Agent)?;
        self.audit.record(self.record(
            workspace,
            scope.pairing(),
            AuditAction::List,
            AuditOutcome::Allowed,
        ));
        Ok(AgentReply::Secrets(
            scope
                .entries()
                .iter()
                .map(|readable| listing(readable.entry, &readable.path))
                .collect(),
        ))
    }

    /// A use, in three steps: decide what the Vault can, holding the Workspace; ask the
    /// Approver about the rest, without it; then, holding it again, remember what was to be
    /// remembered, read the values afresh and decide again each Entry the user wasn't asked
    /// about, since the Vault, or the time, may have changed meanwhile.
    fn use_secrets(
        &self,
        vault: &impl VaultAccess,
        request: UseSecrets,
    ) -> Result<AgentReply, AgentError> {
        let program = program_name(request.command.first().ok_or(AgentError::NoProgram)?);
        if program.is_empty() {
            return Err(AgentError::NoProgram);
        }
        let (asking, first_time) = vault
            .read(|workspace, id| self.decide_use(workspace, id, &request, &program))
            .unwrap_or(Err(AgentError::Locked))?;
        let answered = self.ask(vault, asking, first_time, &UseFor::Program(&program))?;
        vault
            .read(|workspace, id| self.values(workspace, id, request, &program, &answered))
            .unwrap_or(Err(AgentError::Locked))
    }

    /// Decides each Entry a use names, refusing it at the first deny, and returns those the
    /// Approver must be asked about, with the time it was checked.
    fn decide_use(
        &self,
        workspace: &Workspace,
        id: VaultId,
        request: &UseSecrets,
        program: &str,
    ) -> Result<(Vec<Asking>, i64), AgentError> {
        let scope = PairingScope::open(workspace, id, &self.pairing, PairingKind::Agent)?;
        let pairing = scope.pairing();
        let mut resolved = Vec::with_capacity(request.references.len());
        for reference in &request.references {
            resolved.push(scope.resolve(reference)?.0);
        }
        let used_for = UseFor::Program(program);
        // Each Entry is checked, and audited, once, however many of its fields are used.
        let mut checked: Vec<EntryId> = Vec::new();
        let mut asking = Vec::new();
        for (entry, reference) in resolved.iter().zip(&request.references) {
            if checked.contains(&entry.id()) {
                continue;
            }
            checked.push(entry.id());
            let used = UsedEntry::of(entry, reference);
            if let Decision {
                verdict: Verdict::Ask { can_remember },
                by,
            } = self.decide_entry(workspace, &scope, &used_for, &used)?
            {
                asking.push(Asking {
                    prompt: AgentPrompt {
                        pairing: pairing.name().to_owned(),
                        entry_uuid: used.uuid,
                        entry_title: used.title,
                        reference: reference.clone(),
                        program: program.to_owned(),
                        command: request.command.clone(),
                        can_remember,
                        host: None,
                        reveal: false,
                        always_ask: by == DecidingRule::AlwaysAsk,
                        write: None,
                        resolve: false,
                        claimed_for: None,
                    },
                    entry: entry.id(),
                    by,
                });
            }
        }
        Ok((asking, workspace.now().unix_seconds()))
    }

    /// Decides `used_for` of the Entry `used` through the one decision. A deny is audited with
    /// the rule that decided it and refuses the use; an allow is audited only once the values
    /// are handed out, by [`Self::confirm`].
    fn decide_entry(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        used_for: &UseFor<'_>,
        used: &UsedEntry,
    ) -> Result<Decision, AgentError> {
        let decision = self.decision(workspace, scope, used_for, used);
        if decision.verdict == Verdict::Deny {
            return Err(self.denied(workspace, scope, used_for, used, decision.by));
        }
        Ok(decision)
    }

    fn decision(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        used_for: &UseFor<'_>,
        used: &UsedEntry,
    ) -> Decision {
        let agent_use = used_for
            .agent_use()
            .expect("a use with a program or at a host is decided by them");
        decision::decide(
            scope,
            used.id,
            &decision::Use::Agent(&agent_use),
            workspace.now(),
        )
    }

    /// Audits that `rule` denied `used_for` of `used`, and returns the refusal.
    fn denied(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        used_for: &UseFor<'_>,
        used: &UsedEntry,
        rule: DecidingRule,
    ) -> AgentError {
        let mut record = self.entry_record(workspace, scope, used_for, used, AuditOutcome::Denied);
        record.decided_by = Some(rule);
        record.reason = Some("denied".to_owned());
        self.audit.record(record);
        AgentError::Denied {
            reference: used.reference.clone(),
            program: used_for.name().to_owned(),
        }
    }

    fn entry_record(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        used_for: &UseFor<'_>,
        used: &UsedEntry,
        outcome: AuditOutcome,
    ) -> AuditRecord {
        let mut record =
            used_for.audited(self.record(workspace, scope.pairing(), used_for.action(), outcome));
        record.entry = Some(AuditEntry {
            uuid: used.uuid.clone(),
            title: used.title.clone(),
        });
        record
    }

    /// Decides again, as the values are handed out, each Entry of `used` the user didn't
    /// allow at a prompt just now (`answered`): a Standing approval may have ended or been
    /// removed, or a decision changed, while the Approver was asked about another. Each must
    /// still be allowed without asking, or the use is refused, with what the Agent would be
    /// told for that Entry now, and nothing is handed out. Then each allow is audited, with the
    /// rule that decided it, so a refused use logs none.
    fn confirm(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        used_for: &UseFor<'_>,
        used: &[UsedEntry],
        answered: &[EntryId],
    ) -> Result<(), AgentError> {
        let mut allowed = Vec::with_capacity(used.len());
        for used in used.iter().filter(|used| !answered.contains(&used.id)) {
            let decision = self.decision(workspace, scope, used_for, used);
            match decision.verdict {
                Verdict::Allow => allowed.push((used, decision.by)),
                Verdict::Deny => {
                    return Err(self.denied(workspace, scope, used_for, used, decision.by));
                }
                Verdict::Ask { .. } => {
                    let mut record =
                        self.entry_record(workspace, scope, used_for, used, AuditOutcome::Denied);
                    record.reason =
                        Some("no longer allowed without asking after a prompt".to_owned());
                    self.audit.record(record);
                    return Err(AgentError::NoLongerAllowed {
                        reference: used.reference.clone(),
                        program: used_for.name().to_owned(),
                    });
                }
            }
        }
        for (used, by) in allowed {
            let mut record =
                self.entry_record(workspace, scope, used_for, used, AuditOutcome::Allowed);
            record.decided_by = Some(by);
            self.audit.record(record);
        }
        Ok(())
    }

    /// Saves answers the user asked to remember as Agent access decisions, so they reach every
    /// host serving the Vault. A Vault locked meanwhile keeps none of them: the use is refused
    /// as locked anyway. Nor is one kept for an Entry the pairing no longer reaches.
    fn remember(
        &self,
        vault: &impl VaultAccess,
        agent_use: &AgentUse,
        answers: &[(EntryId, AgentDecision)],
    ) {
        vault.edit(|workspace, id| {
            // Only for the Entries the pairing still reaches: while the user was asked, a Merge
            // may have left it needing a new subgroup, or moved it out of the Group it was made
            // with, and an answer remembered there would outlast that (#270).
            let Ok(scope) = PairingScope::open(workspace, id, &self.pairing, PairingKind::Agent)
            else {
                return;
            };
            let reached: Vec<EntryId> = answers
                .iter()
                .map(|(entry, _)| *entry)
                .filter(|entry| scope.entry(*entry).is_some())
                .collect();
            for (entry, decision) in answers {
                if !reached.contains(entry) {
                    continue;
                }
                // Fails only for a revoked pairing or a deleted Entry, which the use then hears.
                let _ = workspace.remember_agent_decision(
                    id,
                    *entry,
                    &self.pairing,
                    agent_use,
                    *decision,
                );
            }
        });
    }

    /// The values a use names, read now, once each Entry the user wasn't asked about just now
    /// is still allowed (see [`Self::confirm`]).
    fn values(
        &self,
        workspace: &Workspace,
        id: VaultId,
        request: UseSecrets,
        program: &str,
        answered: &[EntryId],
    ) -> Result<AgentReply, AgentError> {
        let scope = PairingScope::open(workspace, id, &self.pairing, PairingKind::Agent)?;
        let mut values = Vec::with_capacity(request.references.len());
        let mut used: Vec<UsedEntry> = Vec::new();
        for reference in request.references {
            let (entry, value) = scope.resolve(&reference)?;
            if !used.iter().any(|known| known.id == entry.id()) {
                used.push(UsedEntry::of(entry, &reference));
            }
            values.push(SecretValue::new(reference, value));
        }
        self.confirm(
            workspace,
            &scope,
            &UseFor::Program(program),
            &used,
            answered,
        )?;
        Ok(AgentReply::Values(values))
    }

    fn record(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        action: AuditAction,
        outcome: AuditOutcome,
    ) -> AuditRecord {
        AuditRecord::of(workspace.now().unix_seconds(), pairing, action, outcome)
    }

    /// Asks the Approver about each Entry in `asking`, auditing each answer, and remembers the
    /// answers the user asked to. The first refusal ends it; otherwise it returns the Entries
    /// the user allowed.
    fn ask(
        &self,
        vault: &impl VaultAccess,
        asking: Vec<Asking>,
        first_time: i64,
        used_for: &UseFor<'_>,
    ) -> Result<Vec<EntryId>, AgentError> {
        let name = used_for.name().to_owned();
        let mut answered = Vec::with_capacity(asking.len());
        let mut remember = Vec::new();
        let mut refused = None;
        for asking in asking {
            let reference = asking.prompt.reference.clone();
            let can_remember = asking.prompt.can_remember;
            let (reason, refusal) = match self.ask_approver(&asking.prompt) {
                None => (NOT_ASKED, Some(AgentError::TooManyWaiting(reference))),
                Some(Approval::Allow { remember: wants }) => {
                    if wants && can_remember {
                        remember.push((asking.entry, AgentDecision::Allow));
                        ("allowed and remembered at a prompt", None)
                    } else {
                        ("allowed once at a prompt", None)
                    }
                }
                Some(Approval::Deny { remember: wants }) => {
                    let reason = if wants && can_remember {
                        remember.push((asking.entry, AgentDecision::Deny));
                        "denied and remembered at a prompt"
                    } else {
                        "denied once at a prompt"
                    };
                    let program = name.clone();
                    (reason, Some(AgentError::Denied { reference, program }))
                }
                Some(Approval::Unanswered) => (
                    "nobody answered the prompt in time",
                    Some(AgentError::Unanswered {
                        reference,
                        program: name.clone(),
                    }),
                ),
                Some(Approval::NoApprover) => (
                    "no Approver to ask",
                    Some(match used_for {
                        // Nothing allows a reveal ahead of time, so the user can only be asked.
                        UseFor::Reveal { .. } => AgentError::NoApproverToReveal(reference),
                        // Nor a use of an Entry marked Always ask.
                        _ if asking.by == DecidingRule::AlwaysAsk => {
                            AgentError::AlwaysAskWithNoApprover {
                                reference,
                                program: name.clone(),
                            }
                        }
                        _ => AgentError::NotAllowed {
                            reference,
                            program: name.clone(),
                            // Its answer is never remembered, so only the shells box allows it.
                            shell: matches!(used_for, UseFor::Program(program)
                                if is_shell_or_interpreter(program)),
                        },
                    }),
                ),
            };
            let time = vault
                .read(|workspace, _| workspace.now().unix_seconds())
                .unwrap_or(first_time);
            self.audit.record(used_for.audited(AuditRecord {
                time,
                pairing: asking.prompt.pairing.clone(),
                pairing_id: self.pairing.as_str().to_owned(),
                kind: PairingKind::Agent,
                action: used_for.action(),
                entry: Some(AuditEntry {
                    uuid: asking.prompt.entry_uuid.clone(),
                    title: asking.prompt.entry_title.clone(),
                }),
                program: None,
                method: None,
                host: None,
                field: None,
                outcome: if refusal.is_some() {
                    AuditOutcome::Denied
                } else {
                    AuditOutcome::Allowed
                },
                reason: Some(reason.to_owned()),
                decided_by: Some(asking.by),
                claimed_for: None,
                tool: None,
                source: None,
                approver: None,
            }));
            if refusal.is_some() {
                refused = refusal;
                break;
            }
            answered.push(asking.entry);
        }
        if let Some(agent_use) = used_for.agent_use()
            && !remember.is_empty()
        {
            self.remember(vault, &agent_use, &remember);
        }
        refused.map_or(Ok(answered), Err)
    }
}

/// `http_request`: decided like a use, keyed on the host, then sent hop by hop, each hop's host
/// checked against every used Entry's allowed hosts and its addresses against private ranges.
impl AgentSession {
    fn http_request(
        &self,
        vault: &impl VaultAccess,
        request: HttpRequest,
    ) -> Result<AgentReply, AgentError> {
        let template = Template::check(request)?;
        let (asking, first_time, host) = vault
            .read(|workspace, id| self.decide_http(workspace, id, &template))
            .unwrap_or(Err(AgentError::Locked))?;
        let used_for = UseFor::Http {
            method: &template.method,
            host: &host,
        };
        let answered = self.ask(vault, asking, first_time, &used_for)?;
        // The values are read afresh, and each Entry the user wasn't asked about decided again:
        // the Vault, or the time, may have changed while the user was asked.
        let prepared = vault
            .read(|workspace, id| {
                let scope = PairingScope::open(workspace, id, &self.pairing, PairingKind::Agent)?;
                let prepared = self.prepare(&scope, &template)?;
                self.check_first_host(workspace, scope.pairing(), &prepared, &template.method)?;
                // The user's answers were for the host the request went to then.
                let answered = if prepared.host == host {
                    &answered[..]
                } else {
                    &[]
                };
                let used_for = UseFor::Http {
                    method: &template.method,
                    host: &prepared.host,
                };
                self.confirm(workspace, &scope, &used_for, &prepared.used, answered)?;
                Ok::<_, AgentError>(prepared)
            })
            .unwrap_or(Err(AgentError::Locked))?;
        self.send(vault, &template.method, prepared)
            .map(AgentReply::Http)
    }

    /// Checks the request's host against each used Entry's allowed hosts, then decides each
    /// Entry, refusing it at the first deny, and returns the Entries the Approver must be asked
    /// about, the time, and the host.
    fn decide_http(
        &self,
        workspace: &Workspace,
        id: VaultId,
        template: &Template,
    ) -> Result<(Vec<Asking>, i64, String), AgentError> {
        let scope = PairingScope::open(workspace, id, &self.pairing, PairingKind::Agent)?;
        let pairing = scope.pairing();
        let prepared = self.prepare(&scope, template)?;
        self.check_first_host(workspace, pairing, &prepared, &template.method)?;
        let host = prepared.host.clone();
        let used_for = UseFor::Http {
            method: &template.method,
            host: &host,
        };
        let mut asking = Vec::new();
        for used in &prepared.used {
            if let Decision {
                verdict: Verdict::Ask { can_remember },
                by,
            } = self.decide_entry(workspace, &scope, &used_for, used)?
            {
                asking.push(Asking {
                    prompt: AgentPrompt {
                        pairing: pairing.name().to_owned(),
                        entry_uuid: used.uuid.clone(),
                        entry_title: used.title.clone(),
                        reference: used.reference.clone(),
                        program: host.clone(),
                        command: vec![template.method.clone(), template.request.url.clone()],
                        can_remember,
                        host: Some(host.clone()),
                        reveal: false,
                        always_ask: by == DecidingRule::AlwaysAsk,
                        write: None,
                        resolve: false,
                        claimed_for: None,
                    },
                    entry: used.id,
                    by,
                });
            }
        }
        Ok((asking, workspace.now().unix_seconds(), host))
    }

    /// Refuses the request if a used Entry doesn't allow its first host, auditing it.
    fn check_first_host(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        prepared: &Prepared,
        method: &str,
    ) -> Result<(), AgentError> {
        let Some(used) = prepared
            .used
            .iter()
            .find(|used| allows(&used.allowed_hosts, &prepared.host).is_none())
        else {
            return Ok(());
        };
        let host = redact(&prepared.secrets, &prepared.host);
        let used_for = UseFor::Http {
            method,
            host: &host,
        };
        let mut record = used_for.audited(self.record(
            workspace,
            pairing,
            used_for.action(),
            AuditOutcome::Denied,
        ));
        record.entry = Some(AuditEntry {
            uuid: used.uuid.clone(),
            title: used.title.clone(),
        });
        record.reason = Some("not one of the Entry's allowed hosts".to_owned());
        self.audit.record(record);
        Err(AgentError::HostNotAllowed {
            reference: used.reference.clone(),
            host,
        })
    }

    /// The request with its placeholders filled in from the Entries the pairing reads now.
    fn prepare(
        &self,
        scope: &PairingScope<'_>,
        template: &Template,
    ) -> Result<Prepared, AgentError> {
        let bad = |message: &str| AgentError::BadHttpRequest(message.to_owned());
        let mut values: HashMap<&str, Zeroizing<String>> = HashMap::new();
        let mut used: Vec<UsedEntry> = Vec::new();
        for reference in &template.references {
            let (entry, value) = scope.resolve(reference)?;
            values.insert(reference, value);
            if !used.iter().any(|known| known.id == entry.id()) {
                let mut first = UsedEntry::of(entry, reference);
                first.allowed_hosts = scope.settings().allowed_hosts(entry.id()).to_vec();
                used.push(first);
            }
        }
        let value = |reference: &str| values.get(reference).cloned();
        let mut secrets: Vec<Zeroizing<Vec<u8>>> = Vec::new();
        for value in values.values() {
            secrets.push(Zeroizing::new(value.as_bytes().to_vec()));
            let encoded = percent_encode(value);
            if encoded.as_str() != value.as_str() {
                secrets.push(Zeroizing::new(encoded.as_bytes().to_vec()));
            }
        }
        let request = &template.request;
        let url = expand(&request.url, &value, true);
        let url = url::Url::parse(&url).map_err(|_| bad("the URL isn't one"))?;
        if !matches!(url.scheme(), "https" | "http") {
            return Err(bad("keefast sends only https requests"));
        }
        let host = url_host(&url).ok_or_else(|| bad("the URL has no host"))?;
        let mut headers: Vec<(String, Zeroizing<String>)> = request
            .headers
            .iter()
            .map(|(name, text)| (name.clone(), expand(text, &value, false)))
            .collect();
        if let Some(auth) = &request.basic_auth {
            let header = basic_auth(
                &expand(&auth.username, &value, false),
                &expand(&auth.password, &value, false),
            );
            // What a server echoing the header back would show.
            if let Some(encoded) = header.strip_prefix("Basic ") {
                secrets.push(Zeroizing::new(encoded.as_bytes().to_vec()));
            }
            headers.push(("Authorization".to_owned(), header));
        }
        if headers
            .iter()
            .any(|(_, value)| value.contains(['\r', '\n']))
        {
            return Err(bad("a header's value can't have a line break in it"));
        }
        let body = match &request.body {
            Some(text) => {
                let body = expand(text, &value, false);
                if body.len() > MAX_REQUEST_BODY {
                    return Err(AgentError::BadHttpRequest(format!(
                        "the body may be at most {MAX_REQUEST_BODY} bytes, with its secrets"
                    )));
                }
                Some(Zeroizing::new(body.as_bytes().to_vec()))
            }
            None => None,
        };
        Ok(Prepared {
            url,
            host,
            headers,
            body,
            secrets,
            used,
        })
    }

    /// Sends the request, following redirects by hand so that each hop's host and addresses
    /// are checked before the secrets go there, and redacts the response.
    fn send(
        &self,
        vault: &impl VaultAccess,
        first_method: &str,
        prepared: Prepared,
    ) -> Result<HttpResponse, AgentError> {
        let Prepared {
            mut url,
            mut host,
            headers,
            mut body,
            secrets,
            used,
        } = prepared;
        let mut method = first_method.to_owned();
        let mut redirects = 0;
        let response = loop {
            let mut by_name = true;
            for entry in &used {
                match allows(&entry.allowed_hosts, &host) {
                    Some(Allowed::ByName) => {}
                    Some(Allowed::ByWildcard) => by_name = false,
                    None => {
                        let host = redact(&secrets, &host);
                        self.refused(
                            vault,
                            entry,
                            &method,
                            &host,
                            "redirected to a host the Entry doesn't allow",
                        );
                        return Err(AgentError::RedirectNotAllowed {
                            reference: entry.reference.clone(),
                            host,
                        });
                    }
                }
            }
            let addresses: Vec<IpAddr> = match url.host() {
                Some(url::Host::Ipv4(v4)) => vec![IpAddr::V4(v4)],
                Some(url::Host::Ipv6(v6)) => vec![IpAddr::V6(v6)],
                Some(url::Host::Domain(domain)) => {
                    let port = url.port_or_known_default().unwrap_or(443);
                    self.transport
                        .resolve(domain, port)
                        .map_err(|error| AgentError::HttpFailed(redact(&secrets, &error)))?
                }
                None => return Err(AgentError::BadHttpRequest("the URL has no host".to_owned())),
            };
            if addresses.is_empty() {
                return Err(AgentError::HttpFailed(format!("{host} has no address")));
            }
            let private = addresses
                .iter()
                .find(|address| is_private_address(**address));
            if let Some(address) = private
                && !by_name
            {
                let host = redact(&secrets, &host);
                for entry in &used {
                    self.refused(vault, entry, &method, &host, "at a private address");
                }
                return Err(AgentError::PrivateAddress {
                    host,
                    address: address.to_string(),
                });
            }
            if url.scheme() == "http" && !addresses.iter().all(|a| is_private_address(*a)) {
                let host = redact(&secrets, &host);
                for entry in &used {
                    self.refused(
                        vault,
                        entry,
                        &method,
                        &host,
                        "plain http to a public address",
                    );
                }
                return Err(AgentError::BadHttpRequest(format!(
                    "{host} is a public address, which keefast sends secrets to only over https"
                )));
            }
            let hop = Hop {
                method: &method,
                url: &url,
                addresses: &addresses,
                headers: &headers,
                body: body.as_deref().map(Vec::as_slice),
            };
            let response = self
                .transport
                .send(&hop)
                .map_err(|error| AgentError::HttpFailed(redact(&secrets, &error)))?;
            let location = response
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("location"))
                .map(|(_, value)| value.clone());
            let (true, Some(location)) = (is_redirect(response.status), location) else {
                break response;
            };
            redirects += 1;
            if redirects > MAX_REDIRECTS {
                return Err(AgentError::TooManyRedirects(MAX_REDIRECTS));
            }
            url = url.join(&location).map_err(|_| {
                AgentError::HttpFailed(
                    "the server redirected to something that isn't a URL".to_owned(),
                )
            })?;
            if !matches!(url.scheme(), "https" | "http") {
                return Err(AgentError::HttpFailed(
                    "the server redirected to something other than http or https".to_owned(),
                ));
            }
            host = url_host(&url).ok_or_else(|| {
                AgentError::HttpFailed("the server redirected to a URL without a host".to_owned())
            })?;
            // As browsers do: a 303, and a 301 or 302 after a POST, go on as a GET.
            if (response.status == 303 && method != "HEAD")
                || (matches!(response.status, 301 | 302) && method == "POST")
            {
                method = "GET".to_owned();
                body = None;
            }
        };
        let mut redactor = Redactor::new(secrets.clone());
        let mut redacted = redactor.push(&response.body);
        // A body cut off may end in the start of a secret, which must not be passed on.
        if !response.truncated {
            redacted.extend(redactor.finish());
        }
        let (body, body_encoding) = body_text(redacted);
        Ok(HttpResponse {
            status: response.status,
            url: redact(&secrets, url.as_str()),
            headers: response
                .headers
                .iter()
                .map(|(name, value)| (name.clone(), redact(&secrets, value)))
                .collect(),
            body,
            body_encoding: body_encoding.to_owned(),
            truncated: response.truncated,
        })
    }

    /// Audits a hop refused after the use was allowed.
    fn refused(
        &self,
        vault: &impl VaultAccess,
        entry: &UsedEntry,
        method: &str,
        host: &str,
        reason: &str,
    ) {
        let Some(Some(pairing)) = vault.read(|workspace, id| {
            let scope =
                PairingScope::open(workspace, id, &self.pairing, PairingKind::Agent).ok()?;
            Some(self.record(
                workspace,
                scope.pairing(),
                AuditAction::HttpRequest,
                AuditOutcome::Denied,
            ))
        }) else {
            return;
        };
        let mut record = UseFor::Http { method, host }.audited(pairing);
        record.entry = Some(AuditEntry {
            uuid: entry.uuid.clone(),
            title: entry.title.clone(),
        });
        record.reason = Some(reason.to_owned());
        self.audit.record(record);
    }
}

/// `reveal_secret`: the one way a value reaches the model. Only an Entry marked "Agents may
/// reveal" is revealed, and only once the user allows it at a prompt that says so, every time:
/// no Agent access decision or Default agent policy allows it, though a policy of deny refuses
/// it, as it does a shell.
impl AgentSession {
    fn reveal(
        &self,
        vault: &impl VaultAccess,
        reference: String,
    ) -> Result<AgentReply, AgentError> {
        let (asking, first_time) = vault
            .read(|workspace, id| self.decide_reveal(workspace, id, &reference))
            .unwrap_or(Err(AgentError::Locked))?;
        let field = reference.rsplit_once('#').map_or("", |(_, field)| field);
        self.ask(vault, vec![asking], first_time, &UseFor::Reveal { field })?;
        // The value is read afresh, and the mark checked again: either may have changed while
        // the user was asked.
        vault
            .read(|workspace, id| {
                let scope = PairingScope::open(workspace, id, &self.pairing, PairingKind::Agent)?;
                let (entry, value) = scope.resolve(&reference)?;
                if !scope.settings().agents_may_reveal(entry.id()) {
                    return Err(AgentError::NotRevealable(reference.clone()));
                }
                Ok(AgentReply::Values(vec![SecretValue::new(
                    reference.clone(),
                    value,
                )]))
            })
            .unwrap_or(Err(AgentError::Locked))
    }

    /// Refuses, and audits, a reveal of an unmarked Entry, or one the Default agent policy
    /// denies; otherwise returns the prompt to ask, with the time it was checked.
    fn decide_reveal(
        &self,
        workspace: &Workspace,
        id: VaultId,
        reference: &str,
    ) -> Result<(Asking, i64), AgentError> {
        let scope = PairingScope::open(workspace, id, &self.pairing, PairingKind::Agent)?;
        let (settings, pairing) = (scope.settings(), scope.pairing());
        let (entry, _) = scope.resolve(reference)?;
        let refusal = if !settings.agents_may_reveal(entry.id()) {
            Some((
                "not marked Agents may reveal",
                None,
                AgentError::NotRevealable(reference.to_owned()),
            ))
        } else if settings.default_agent_policy() == DefaultAgentPolicy::Deny {
            Some((
                "denied",
                Some(DecidingRule::DefaultAgentPolicy),
                AgentError::Denied {
                    reference: reference.to_owned(),
                    program: REVEAL.to_owned(),
                },
            ))
        } else {
            None
        };
        if let Some((reason, decided_by, error)) = refusal {
            let field = reference.rsplit_once('#').map_or("", |(_, field)| field);
            let mut record = UseFor::Reveal { field }.audited(self.record(
                workspace,
                pairing,
                AuditAction::Reveal,
                AuditOutcome::Denied,
            ));
            record.entry = Some(AuditEntry {
                uuid: entry.id().to_hex(),
                title: entry.title().to_owned(),
            });
            record.reason = Some(reason.to_owned());
            record.decided_by = decided_by;
            self.audit.record(record);
            return Err(error);
        }
        let asking = Asking {
            prompt: AgentPrompt {
                pairing: pairing.name().to_owned(),
                entry_uuid: entry.id().to_hex(),
                entry_title: entry.title().to_owned(),
                reference: reference.to_owned(),
                program: REVEAL.to_owned(),
                command: vec![REVEAL.to_owned(), reference.to_owned()],
                can_remember: false,
                host: None,
                reveal: true,
                always_ask: false,
                write: None,
                resolve: false,
                claimed_for: None,
            },
            entry: entry.id(),
            by: DecidingRule::Prompt,
        };
        Ok((asking, workspace.now().unix_seconds()))
    }
}

/// `text` with every secret in `secrets` replaced.
fn redact(secrets: &[Zeroizing<Vec<u8>>], text: &str) -> String {
    let mut redactor = Redactor::new(secrets.to_vec());
    let mut out = redactor.push(text.as_bytes());
    out.extend(redactor.finish());
    String::from_utf8_lossy(&out).into_owned()
}

/// The Agent pairings that can use `entry`: those whose own subgroup, or a subgroup they read,
/// holds it; none while it is Hidden from Agents. The desktop app's Entry editor offers
/// decisions for these; Gateway pairings take none, so they aren't among them.
pub fn pairings_reading(vault: &Vault, entry: EntryId) -> Vec<AgentPairing> {
    AgentSettings::of(vault)
        .pairings()
        .iter()
        .filter(|pairing| {
            PairingScope::of(vault, pairing.id(), PairingKind::Agent)
                .is_some_and(|scope| scope.entry(entry).is_some())
        })
        .cloned()
        .collect()
}

fn listing(entry: &Entry, path: &str) -> SecretListing {
    let password = entry.password().expose_secret();
    let mut fields: Vec<String> = [
        ("password", password),
        ("username", entry.username()),
        ("url", entry.url()),
    ]
    .into_iter()
    .filter(|(_, value)| !value.is_empty())
    .map(|(name, _)| name.to_owned())
    .collect();
    fields.extend(entry.custom_fields().iter().map(|field| field.name.clone()));
    SecretListing {
        title: entry.title().to_owned(),
        username: entry.username().to_owned(),
        url: entry.url().to_owned(),
        tags: entry.tags().to_vec(),
        fields,
        reference: SecretReference {
            uuid: entry.id().to_hex(),
            path: path.to_owned(),
        },
    }
}
