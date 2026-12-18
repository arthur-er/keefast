//! `GatewaySession`: one Gateway pairing's requests, handled against a Workspace, as
//! [`AgentSession`](crate::AgentSession) handles an Agent pairing's.
//!
//! A Gateway sees what an Agent pairing would (the Entries in its Pairing scope, never their
//! notes), through the same [`PairingScope`], and lists them as the Entry mapping says. Each
//! request reads the pairing afresh from the Vault, so a revoked one stops at once, and a
//! pairing of the other kind is refused as unknown. A resolve is decided by the one decision
//! Agent pairings' uses share ([`crate::decision`]): the Standing approval each of the
//! pairing's Groups carries allows it without a prompt, except for an Entry marked Always ask,
//! whose resolve asks the session's [`Approver`] and waits for the answer, without holding the
//! Workspace (ADR 0016 "Gateways are pairings like any other"). Denied, unanswered, with no
//! Approver online, with too many of the pairing's resolves waiting already, or called off as
//! the gateway goes away, it is refused as [`GatewayError::NotApproved`], which a gateway tells
//! apart from not found, not writable and locked, with a reason it can read ([`Unapproved`]).
//! It waits [`GATEWAY_APPROVAL_TIMEOUT`] at most, less than a gateway's own deadline, so the
//! refusal reaches it before it gives up. Every call but `whoami` goes to the audit log, never
//! with a value.

use std::sync::Arc;
use std::time::{Duration, Instant};

use keefast_core::EntryId;
use keefast_workspace::{VaultId, VaultLocation, Workspace};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::items::{GatewayItem, gateway_item};
use crate::approver::{
    AgentPrompt, Approval, Approver, Ask, Asked, CallOff, MAX_SHOWN_REFERENCE, MAX_SHOWN_TITLE,
    NoApprover, RESOLVE, one_line,
};
use crate::audit::{
    AuditAction, AuditEntry, AuditOutcome, AuditRecord, AuditSink, ClaimedFor, DecidingRule,
};
use crate::decision::{self, ResolveDecision};
use crate::scope::{PairingScope, Readable, ScopeError, scope_group_path};
use crate::{AgentPairing, AgentPairingId, PairingKind, VaultAccess};

/// The longest Vault name `whoami` answers with, in characters.
const MAX_VAULT_NAME: usize = 512;

/// How long a Gateway's resolve of an Entry marked Always ask waits for the user's answer:
/// shorter than the minute a gateway such as agentes-chat waits for keefast, so that the
/// refusal reaches it before it gives up, and the countdown an Approver shows is what is left.
pub const GATEWAY_APPROVAL_TIMEOUT: Duration = Duration::from_secs(45);

/// How many of one Gateway pairing's resolves and writes may wait for the user at once. A chat
/// gateway asks for a few people at a time; past this, a resolve or a write that would ask is
/// refused at once, and nobody is shown it, so a gateway can neither flood an Approver with
/// prompts nor hold the host's threads.
pub const MAX_WAITING_RESOLVES: usize = 4;

/// Why a Gateway's request was refused. Each has a code the Gateway tells apart, and a message
/// of keefast's own, which never holds a value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GatewayError {
    #[error(
        "keefast needs a Gateway pairing's token: Authorization: Bearer <token>, from \
         `keefast-agent pairing add --gateway`"
    )]
    Unauthorized,
    #[error(
        "keefast is locked: ask its operator to unlock it with `keefast-agent unlock`, then try \
         again"
    )]
    Locked,
    #[error(
        "keefast has no such item for this pairing: its Entry is gone, or no longer in the \
         pairing's scope"
    )]
    NotFound,
    /// A body that isn't what the route takes. The message says what it takes, never what was
    /// sent, which may hold a value.
    #[error("keefast can't read that request: {0}")]
    InvalidInput(&'static str),
    /// A write by a pairing without the right to write, or whose own subgroup is gone.
    #[error(
        "this Gateway pairing may only read: give it the right to write, with `keefast-agent \
         pairing add --gateway <name> --write` or in the desktop app, to create and change logins"
    )]
    ReadOnly,
    /// A write to an Entry or a Group the pairing sees, but may not write: outside its own
    /// subgroup without "may write in its scope", or one the user must be asked about.
    #[error(
        "keefast doesn't let this pairing write there: a Gateway creates and changes logins only \
         in its own subgroup, unless its user lets it write anywhere in its scope"
    )]
    NotWritable,
    /// A login to create in a Group the pairing doesn't reach, or that doesn't exist.
    #[error(
        "keefast has no such Group for this pairing: name one it reaches by its path from the \
         root group, `/` for the root group itself, or by its UUID"
    )]
    NoSuchGroup,
    /// A resolve of an Entry marked Always ask that its user didn't allow at a prompt.
    #[error("{0}")]
    NotApproved(Unapproved),
    /// A write that asks its user, to an Entry marked Always ask or one that would push a
    /// version out of an Entry's history, that they didn't allow at a prompt.
    #[error("{}", .0.write_message())]
    WriteNotApproved(Unapproved),
}

/// Why a resolve that asks the user, of an Entry marked Always ask, got no value. Each is the
/// refusal `not_approved`, with its [`Self::reason`] for a gateway to read; the message says it
/// in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unapproved {
    #[error(
        "keefast's user denied this resolve: the Entry is marked Always ask, so each resolve \
         asks them on an Approver"
    )]
    Denied,
    #[error(
        "nobody answered keefast's prompt for this resolve in time: the Entry is marked Always \
         ask, so each resolve waits a while for its user's answer on an Approver; try again \
         when they can answer"
    )]
    Unanswered,
    #[error(
        "the Entry is marked Always ask, so each resolve asks keefast's user, and there is no \
         Approver to ask them now: ask them to open keefast on their desktop, paired with this \
         host as an Approver, then try again"
    )]
    NoApprover,
    #[error(
        "too many of this pairing's resolves already wait for keefast's user to answer: the \
         Entry is marked Always ask, so each resolve asks them; try again once they have \
         answered"
    )]
    TooManyWaiting,
    /// The gateway went away while its user was asked: nobody hears this answer.
    #[error("the gateway went away before keefast's user answered")]
    Withdrawn,
    /// A write allowed at a prompt, but the Vault changed meanwhile so that it was no longer
    /// the write its user was shown: nothing was written. Never a resolve's.
    #[error(
        "the Vault changed while keefast's user was asked, so nothing was written: try again, \
         and keefast will decide it afresh"
    )]
    Changed,
}

impl Unapproved {
    /// Its `reason` in the API's refusal: `denied`, `unanswered`, `no_approver`,
    /// `too_many_waiting` or `withdrawn`.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Denied => "denied",
            Self::Unanswered => "unanswered",
            Self::NoApprover => "no_approver",
            Self::TooManyWaiting => "too_many_waiting",
            Self::Withdrawn => "withdrawn",
            Self::Changed => "changed",
        }
    }

    /// What a gateway is told of a write refused so.
    fn write_message(self) -> &'static str {
        match self {
            Self::Denied => {
                "keefast's user denied this write: it needs their say each time, as the Entry is \
                 marked Always ask, or as the change would push the oldest version of the Entry \
                 out of its history"
            }
            Self::Unanswered => {
                "nobody answered keefast's prompt for this write in time: it needs its user's say \
                 each time; try again when they can answer"
            }
            Self::NoApprover => {
                "this write needs keefast's user's say each time, and there is no Approver to ask \
                 them now: ask them to open keefast on their desktop, paired with this host as an \
                 Approver, then try again"
            }
            Self::TooManyWaiting => {
                "too many of this pairing's resolves and writes already wait for keefast's user \
                 to answer: try again once they have answered"
            }
            Self::Withdrawn => "the gateway went away before keefast's user answered",
            Self::Changed => {
                "the Vault changed while keefast's user was asked, so nothing was written: try \
                 again, and keefast will decide it afresh"
            }
        }
    }

    /// As [`Self::logged`], for a write.
    pub(super) fn logged_write(self) -> &'static str {
        match self {
            Self::TooManyWaiting => {
                "not asked: too many of the pairing's resolves and writes were waiting for an \
                 answer"
            }
            other => other.logged(),
        }
    }

    /// Why, as the audit log says it.
    fn logged(self) -> &'static str {
        match self {
            Self::Denied => "denied once at a prompt",
            Self::Unanswered => "nobody answered the prompt in time",
            Self::NoApprover => "no Approver to ask",
            Self::TooManyWaiting => {
                "not asked: too many of the pairing's resolves were waiting for an answer"
            }
            Self::Withdrawn => {
                "the gateway went away before anyone answered: the prompt was withdrawn"
            }
            Self::Changed => {
                "allowed once at a prompt, but the Vault changed before it was written"
            }
        }
    }
}

impl From<ScopeError> for GatewayError {
    fn from(error: ScopeError) -> Self {
        match error {
            ScopeError::Locked => Self::Locked,
            ScopeError::NotPaired => Self::Unauthorized,
        }
    }
}

impl GatewayError {
    /// Its `code` in the API's errors.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::Locked => "locked",
            Self::NotFound => "not_found",
            Self::InvalidInput(_) => "invalid_input",
            Self::ReadOnly => "read_only",
            Self::NotWritable => "not_writable",
            Self::NoSuchGroup => "not_found",
            Self::NotApproved(_) | Self::WriteNotApproved(_) => "not_approved",
        }
    }

    /// Why the user didn't allow it, for `not_approved` only.
    pub fn unapproved(&self) -> Option<Unapproved> {
        match self {
            Self::NotApproved(unapproved) | Self::WriteNotApproved(unapproved) => Some(*unapproved),
            _ => None,
        }
    }

    /// Its `reason` in the API's errors, for `not_approved` only.
    pub fn reason(&self) -> Option<&'static str> {
        self.unapproved().map(Unapproved::reason)
    }
}

/// Who a Gateway is, as `GET /whoami` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Whoami {
    /// The Vault's name, or its file's when it has none.
    pub vault: String,
    pub pairing: String,
    /// The Groups of its Pairing scope, by their paths from the root Group, `/` for the root
    /// Group itself, the whole Vault: its own subgroup first. Called `subgroups` since it named
    /// the Agent group's subgroups before a scope could be any Groups (ADR 0016).
    pub subgroups: Vec<String>,
    /// Whether it may create and change logins in its own subgroup.
    pub can_write: bool,
    /// Whether it may also create logins in any Group of its scope, and change those it lists:
    /// never without `can_write`.
    pub can_write_in_scope: bool,
}

/// The items a Gateway lists, and a tag that changes whenever they do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub items: Vec<GatewayItem>,
    /// An `ETag`, quoted: the same for the same items, so a Gateway polling a Vault that hasn't
    /// changed hears "not modified".
    #[serde(skip)]
    pub etag: String,
}

/// A resolve, as `POST /items/{ref}/resolve` takes it: `{ field, for? }`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Resolve {
    pub field: Field,
    /// Whom the Gateway says the value is for: its claim, which keefast logs and can't verify.
    #[serde(default, rename = "for")]
    pub claimed_for: Option<ClaimedFor>,
}

/// The field a resolve asks for. Both read the Entry's password: a login's is its password,
/// and a key's is its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Password,
    Key,
}

/// What a call is audited as: its action, the Gateway's claim of whom it was for, what a write
/// named, for a record that finds no Entry, and, on the look after its user allowed a write,
/// the prompt they allowed it at.
#[derive(Clone, Copy)]
pub(super) struct Call<'a> {
    pub action: AuditAction,
    pub claimed_for: Option<&'a ClaimedFor>,
    pub named: Option<&'a str>,
    pub answered: Option<&'a Asking>,
}

impl<'a> Call<'a> {
    /// A call that names no Entry the log can't find, and asks nobody.
    pub(super) fn of(action: AuditAction, claimed_for: Option<&'a ClaimedFor>) -> Self {
        Self {
            action,
            claimed_for,
            named: None,
            answered: None,
        }
    }
}

/// One Gateway pairing's requests.
#[derive(Clone)]
pub struct GatewaySession {
    pairing: AgentPairingId,
    audit: Arc<dyn AuditSink>,
    approver: Arc<dyn Approver>,
}

/// What the first look at the Vault decided about a resolve.
enum Decided {
    /// Allowed without asking: the value.
    Value(SecretString),
    /// The user must be asked.
    Ask(Box<Asking>),
}

/// A resolve or a write the user is asked about.
pub(super) struct Asking {
    pub prompt: AgentPrompt,
    /// The Entry as the log names it, by its title whole: the prompt shows it cut short.
    pub entry: AuditEntry,
    /// The rule it asks by, and its answer is logged under.
    pub by: DecidingRule,
    /// When the first look was, by the Workspace's clock and by this machine's.
    pub time: i64,
    pub since: Instant,
}

impl Asking {
    /// The Workspace's time now, or, while the Vault can't be read, the first look's plus what
    /// has passed since.
    pub(super) fn now(&self, vault: &impl VaultAccess) -> i64 {
        vault
            .read(|workspace, _| workspace.now().unix_seconds())
            .unwrap_or_else(|| {
                let passed = i64::try_from(self.since.elapsed().as_secs()).unwrap_or(i64::MAX);
                self.time.saturating_add(passed)
            })
    }
}

impl GatewaySession {
    /// A session for the Gateway pairing `pairing`, recording what it does in `audit`, with
    /// nobody to ask: a resolve of an Entry marked Always ask is refused until
    /// [`Self::with_approver`] gives one.
    pub fn new(pairing: AgentPairingId, audit: Arc<dyn AuditSink>) -> Self {
        Self {
            pairing,
            audit,
            approver: Arc::new(NoApprover),
        }
    }

    /// Asks `approver` about resolves of Entries marked Always ask.
    pub fn with_approver(mut self, approver: Arc<dyn Approver>) -> Self {
        self.approver = approver;
        self
    }

    pub fn pairing(&self) -> &AgentPairingId {
        &self.pairing
    }

    /// Audits `call` on `entry`: allowed without a `refusal`, denied with one, and never with a
    /// value.
    pub(super) fn audit(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        call: &Call<'_>,
        entry: Option<(EntryId, &str)>,
        refusal: Option<&str>,
    ) {
        self.audit
            .record(self.record(workspace, pairing, call, entry, refusal));
    }

    /// As [`Self::audit`], for a call `decided_by` a rule of the one decision.
    pub(super) fn audit_decided(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        call: &Call<'_>,
        entry: Option<(EntryId, &str)>,
        refusal: Option<&str>,
        decided_by: Option<DecidingRule>,
    ) {
        let mut record = self.record(workspace, pairing, call, entry, refusal);
        record.decided_by = decided_by;
        self.audit.record(record);
    }

    /// Writes `record`, as a caller of [`Self::record`] added to it, to the audit log.
    pub(super) fn log(&self, record: AuditRecord) {
        self.audit.record(record);
    }

    /// The record [`Self::audit`] writes, for a caller to add to.
    pub(super) fn record(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        call: &Call<'_>,
        entry: Option<(EntryId, &str)>,
        refusal: Option<&str>,
    ) -> AuditRecord {
        let outcome = match refusal {
            Some(_) => AuditOutcome::Denied,
            None => AuditOutcome::Allowed,
        };
        let mut record = AuditRecord::of(
            workspace.now().unix_seconds(),
            pairing,
            call.action,
            outcome,
        );
        record.entry = match entry {
            Some((id, title)) => Some(AuditEntry {
                uuid: id.to_hex(),
                title: title.to_owned(),
            }),
            None => call.named.and_then(AuditEntry::named),
        };
        record.reason = refusal.map(str::to_owned);
        record.claimed_for = call.claimed_for.and_then(ClaimedFor::capped);
        // Refused on the look after its user allowed it: their allow came to nothing.
        if let (Some(asked), Some(refusal)) = (call.answered, refusal) {
            if entry.is_none() {
                record.entry = Some(asked.entry.clone());
            }
            record.reason = Some(format!(
                "allowed once at a prompt, but by the time it was written: {refusal}"
            ));
            record.decided_by = Some(asked.by);
        }
        record
    }

    pub fn whoami(&self, vault: &impl VaultAccess) -> Result<Whoami, GatewayError> {
        self.read(vault, |workspace, id, scope| {
            let open = workspace.readable_vault(id).ok_or(GatewayError::Locked)?;
            let pairing = scope.pairing();
            let groups = std::iter::once(pairing.group()).chain(pairing.scope().iter().copied());
            Ok(Whoami {
                vault: vault_name(&open.vault().name(), open.location()),
                pairing: pairing.name().to_owned(),
                subgroups: groups
                    .filter_map(|group| scope_group_path(open.vault(), group))
                    .collect(),
                can_write: pairing.can_create(),
                can_write_in_scope: scope.writes_in_scope(),
            })
        })
    }

    /// The Entries the pairing reads that map to items, logged as one `list`.
    pub fn list(&self, vault: &impl VaultAccess) -> Result<Listing, GatewayError> {
        self.read(vault, |workspace, _, scope| {
            let pairing = scope.pairing();
            let items: Vec<GatewayItem> = scope
                .entries()
                .iter()
                .filter_map(|readable| gateway_item(readable.entry))
                .collect();
            let list = Call::of(AuditAction::List, None);
            self.audit(workspace, pairing, &list, None, None);
            let json = serde_json::to_vec(&items).expect("items are plain JSON");
            let digest = Sha256::digest(&json);
            let etag: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
            Ok(Listing {
                items,
                etag: format!("\"{etag}\""),
            })
        })
    }

    /// The value of the item `reference`: the Entry's password, whichever field is asked for,
    /// as [`Self::resolve_until`] gives it to a caller that never goes away.
    pub fn resolve(
        &self,
        vault: &impl VaultAccess,
        reference: &str,
        request: &Resolve,
    ) -> Result<SecretString, GatewayError> {
        self.resolve_until(vault, reference, request, &CallOff::new())
    }

    /// The value of the item `reference`: the Entry's password, whichever field is asked for.
    /// The one decision allows it without a prompt, by the Standing approval each of the
    /// pairing's Groups carries, whatever the Default agent policy or an Agent access decision
    /// says. For an Entry marked Always ask it asks the Approver, in three steps: decide, holding
    /// the Workspace; ask, without it, for up to [`GATEWAY_APPROVAL_TIMEOUT`], unless
    /// [`MAX_WAITING_RESOLVES`] of the pairing's resolves wait already, or until `call_off`,
    /// when the gateway goes away; then, holding it again, read the pairing and the Entry
    /// afresh, so that a lock, a revoke, or the Entry leaving the pairing's reach while the user
    /// was asked is answered as such, and hand out the value the Entry holds then. Each resolve
    /// asks again: the answer is never remembered. The log says what happened, when it did,
    /// and that the user had allowed a value nobody got.
    pub fn resolve_until(
        &self,
        vault: &impl VaultAccess,
        reference: &str,
        request: &Resolve,
        call_off: &CallOff,
    ) -> Result<SecretString, GatewayError> {
        let call = Call::of(AuditAction::Resolve, request.claimed_for.as_ref());
        let asking = match self.read(vault, |workspace, _, scope| {
            self.decide_resolve(workspace, scope, &call, reference)
        })? {
            Decided::Value(value) => return Ok(value),
            Decided::Ask(asking) => asking,
        };
        if let Some(unapproved) = self.ask_user(&asking.prompt, call_off) {
            self.audit_refused_answer(&asking, &call, asking.now(vault), unapproved.logged());
            return Err(GatewayError::NotApproved(unapproved));
        }
        // Allowed as the gateway went away: nobody would get the value, so none is read.
        if call_off.is_called_off() {
            self.audit_refused_answer(
                &asking,
                &call,
                asking.now(vault),
                "allowed once at a prompt, but the gateway went away before the value was \
                 handed out",
            );
            return Err(GatewayError::NotApproved(Unapproved::Withdrawn));
        }
        let handed = self.read(vault, |workspace, _, scope| {
            let Some(readable) = reachable(scope, reference) else {
                return Ok(None);
            };
            let entry = readable.entry;
            let item = Some((entry.id(), entry.title()));
            let mut record = self.record(workspace, scope.pairing(), &call, item, None);
            record.decided_by = Some(DecidingRule::AlwaysAsk);
            record.reason = Some("allowed once at a prompt".to_owned());
            self.audit.record(record);
            Ok(Some(password(entry)))
        });
        // The user allowed it, but the value can't be handed out: log the answer as a refusal,
        // with why and when, so the log never shows an allow that handed out nothing.
        let (unhanded, refusal) = match handed {
            Ok(Some(value)) => return Ok(value),
            Ok(None) => (
                "allowed once at a prompt, but the Entry had left the pairing's reach (hidden, \
                 moved, recycled or out of its scope) before the value was handed out",
                GatewayError::NotFound,
            ),
            Err(GatewayError::Locked) => (
                "allowed once at a prompt, but keefast was locked before the value was handed out",
                GatewayError::Locked,
            ),
            Err(GatewayError::Unauthorized) => (
                "allowed once at a prompt, but the pairing was revoked before the value was \
                 handed out",
                GatewayError::Unauthorized,
            ),
            Err(error) => return Err(error),
        };
        self.audit_refused_answer(&asking, &call, asking.now(vault), unhanded);
        Err(refusal)
    }

    /// Asks the Approver `prompt`, for up to [`GATEWAY_APPROVAL_TIMEOUT`], unless
    /// [`MAX_WAITING_RESOLVES`] of the pairing's resolves and writes wait already, or until
    /// `call_off`: `None` if the user allowed it, or else why not.
    pub(super) fn ask_user(&self, prompt: &AgentPrompt, call_off: &CallOff) -> Option<Unapproved> {
        let asked = self.approver.ask_as(&Ask {
            prompt,
            asker: self.pairing.as_str(),
            waiting_at_most: MAX_WAITING_RESOLVES,
            wait: GATEWAY_APPROVAL_TIMEOUT,
            call_off,
        });
        match asked {
            // Offered no remembering, so a wish to is ignored.
            Asked::Answered(Approval::Allow { .. }) => None,
            Asked::Answered(Approval::Deny { .. }) => Some(Unapproved::Denied),
            Asked::Answered(Approval::Unanswered) => Some(Unapproved::Unanswered),
            Asked::Answered(Approval::NoApprover) => Some(Unapproved::NoApprover),
            Asked::TooManyWaiting => Some(Unapproved::TooManyWaiting),
            Asked::Withdrawn => Some(Unapproved::Withdrawn),
        }
    }

    /// The first look at a resolve: the Entry, if the pairing reaches it as an item, and what
    /// the one decision says of it, which is only ever the Standing approval of the pairing's
    /// Groups or Always ask.
    fn decide_resolve(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        call: &Call<'_>,
        reference: &str,
    ) -> Result<Decided, GatewayError> {
        let pairing = scope.pairing();
        let Some(readable) = reachable(scope, reference) else {
            self.audit(workspace, pairing, call, None, Some("not found"));
            return Err(GatewayError::NotFound);
        };
        let entry = readable.entry;
        match decision::decide_resolve(scope, readable) {
            ResolveDecision::StandingApproval => {
                let item = Some((entry.id(), entry.title()));
                let mut record = self.record(workspace, pairing, call, item, None);
                record.decided_by = Some(DecidingRule::StandingApproval);
                self.audit.record(record);
                Ok(Decided::Value(password(entry)))
            }
            ResolveDecision::AlwaysAsk => {
                let reference =
                    one_line(&format!("{}#password", readable.path), MAX_SHOWN_REFERENCE);
                Ok(Decided::Ask(Box::new(Asking {
                    prompt: AgentPrompt {
                        pairing: pairing.name().to_owned(),
                        entry_uuid: entry.id().to_hex(),
                        entry_title: one_line(entry.title(), MAX_SHOWN_TITLE),
                        command: vec![RESOLVE.to_owned(), reference.clone()],
                        reference,
                        program: RESOLVE.to_owned(),
                        can_remember: false,
                        host: None,
                        reveal: false,
                        always_ask: true,
                        write: None,
                        resolve: true,
                        claimed_for: call.claimed_for.and_then(ClaimedFor::capped),
                    },
                    entry: AuditEntry {
                        uuid: entry.id().to_hex(),
                        title: entry.title().to_owned(),
                    },
                    by: DecidingRule::AlwaysAsk,
                    time: workspace.now().unix_seconds(),
                    since: Instant::now(),
                })))
            }
        }
    }

    /// Audits a resolve or a write refused at or after its prompt, at `time`, for `reason`, as
    /// decided by the rule it asked by, with the pairing and the Entry as they were asked about,
    /// since the pairing may be gone by then.
    pub(super) fn audit_refused_answer(
        &self,
        asking: &Asking,
        call: &Call<'_>,
        time: i64,
        reason: &str,
    ) {
        self.audit.record(AuditRecord {
            time,
            pairing: asking.prompt.pairing.clone(),
            pairing_id: self.pairing.as_str().to_owned(),
            kind: PairingKind::Gateway,
            action: call.action,
            entry: Some(asking.entry.clone()),
            program: None,
            method: None,
            host: None,
            field: None,
            outcome: AuditOutcome::Denied,
            reason: Some(reason.to_owned()),
            decided_by: Some(asking.by),
            claimed_for: call.claimed_for.and_then(ClaimedFor::capped),
            tool: None,
            source: None,
            approver: None,
        });
    }

    /// Runs `f` with the pairing's scope, read afresh: `Locked` while the Vault is, and
    /// `Unauthorized` once the pairing is gone or if it isn't a Gateway pairing.
    fn read<T>(
        &self,
        vault: &impl VaultAccess,
        f: impl FnOnce(&Workspace, VaultId, &PairingScope<'_>) -> Result<T, GatewayError>,
    ) -> Result<T, GatewayError> {
        vault
            .read(|workspace, id| {
                let scope = PairingScope::open(workspace, id, &self.pairing, PairingKind::Gateway)?;
                f(workspace, id, &scope)
            })
            .unwrap_or(Err(GatewayError::Locked))
    }
}

/// The name `whoami` gives the Vault: its own, or else its file's, never empty.
fn vault_name(name: &str, location: &VaultLocation) -> String {
    let name = name.trim();
    let name = if name.is_empty() {
        let path = match location {
            VaultLocation::Local(path) => path.clone(),
            VaultLocation::Dropbox(path) => std::path::PathBuf::from(path),
        };
        path.file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .filter(|stem| !stem.is_empty())
            .unwrap_or_else(|| "keefast".to_owned())
    } else {
        name.to_owned()
    };
    name.chars().take(MAX_VAULT_NAME).collect()
}

/// The Entry the item `reference` names, if the pairing reaches it and it maps to an item.
fn reachable<'s, 'v>(scope: &'s PairingScope<'v>, reference: &str) -> Option<&'s Readable<'v>> {
    EntryId::from_hex(reference)
        .and_then(|id| scope.entry(id))
        .filter(|readable| gateway_item(readable.entry).is_some())
}

/// The value a resolve hands out: the Entry's password, whichever field was asked for.
fn password(entry: &keefast_core::Entry) -> SecretString {
    SecretString::from(entry.password().expose_secret().to_owned())
}
