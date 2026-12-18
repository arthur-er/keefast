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
//! Workspace (ADR 0016 "Gateways are pairings like any other"). Denied, unanswered, or with no
//! Approver online, it is refused as [`GatewayError::NotApproved`], which a gateway tells apart
//! from not found, not writable and locked. Every call but `whoami` goes to the audit log,
//! never with a value.

use std::sync::Arc;

use keefast_core::EntryId;
use keefast_workspace::{VaultId, VaultLocation, Workspace};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::items::{GatewayItem, gateway_item};
use crate::approver::{AgentPrompt, Approval, Approver, NoApprover, RESOLVE};
use crate::audit::{
    AuditAction, AuditEntry, AuditOutcome, AuditRecord, AuditSink, ClaimedFor, DecidingRule,
};
use crate::decision::{self, Verdict};
use crate::scope::{PairingScope, Readable, ScopeError, scope_group_path};
use crate::{AgentPairing, AgentPairingId, PairingKind, VaultAccess};

/// The longest Vault name `whoami` answers with, in characters.
const MAX_VAULT_NAME: usize = 512;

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
    /// A change to an Entry the pairing sees outside its own subgroup.
    #[error(
        "keefast doesn't let this pairing change that Entry: a Gateway changes only the logins \
         in its own subgroup"
    )]
    NotWritable,
    /// A resolve of an Entry marked Always ask that its user didn't allow at a prompt.
    #[error("{0}")]
    NotApproved(Unapproved),
}

/// Why a resolve that asks the user, of an Entry marked Always ask, got no value. Each is the
/// refusal `not_approved`; the message says which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Unapproved {
    #[error(
        "keefast's user denied this resolve: the Entry is marked Always ask, so each resolve \
         asks them on an Approver"
    )]
    Denied,
    #[error(
        "nobody answered keefast's prompt for this resolve in time: the Entry is marked Always \
         ask, so each resolve waits up to a minute for its user's answer on an Approver"
    )]
    Unanswered,
    #[error(
        "the Entry is marked Always ask, so each resolve asks keefast's user, and there is no \
         Approver to ask them now: ask them to open keefast on their desktop, paired with this \
         host as an Approver, then try again"
    )]
    NoApprover,
}

impl Unapproved {
    /// Why, as the audit log says it.
    fn reason(self) -> &'static str {
        match self {
            Self::Denied => "denied once at a prompt",
            Self::Unanswered => "nobody answered the prompt in time",
            Self::NoApprover => "no Approver to ask",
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
            Self::NotApproved(_) => "not_approved",
        }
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

/// What a call is audited as: its action and the Gateway's claim of whom it was for.
pub(super) struct Call<'a> {
    pub action: AuditAction,
    pub claimed_for: Option<&'a ClaimedFor>,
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
    /// The user must be asked, with this prompt, at this time.
    Ask { prompt: Box<AgentPrompt>, time: i64 },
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

    /// The record [`Self::audit`] writes, for a caller to add to.
    fn record(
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
        record.entry = entry.map(|(id, title)| AuditEntry {
            uuid: id.to_hex(),
            title: title.to_owned(),
        });
        record.reason = refusal.map(str::to_owned);
        record.claimed_for = call.claimed_for.and_then(ClaimedFor::capped);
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
            let list = Call {
                action: AuditAction::List,
                claimed_for: None,
            };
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

    /// The value of the item `reference`: the Entry's password, whichever field is asked for.
    /// The one decision allows it without a prompt, by the Standing approval each of the
    /// pairing's Groups carries, whatever the Default agent policy or an Agent access decision
    /// says. For an Entry marked Always ask it asks the Approver, in three steps: decide, holding
    /// the Workspace; ask, without it, for up to the Approver's timeout; then, holding it again,
    /// read the pairing and the Entry afresh, so that a lock, a revoke, or the Entry leaving the
    /// scope while the user was asked is answered as such, and hand out the value. Each resolve
    /// asks again: the answer is never remembered.
    pub fn resolve(
        &self,
        vault: &impl VaultAccess,
        reference: &str,
        request: &Resolve,
    ) -> Result<SecretString, GatewayError> {
        let call = Call {
            action: AuditAction::Resolve,
            claimed_for: request.claimed_for.as_ref(),
        };
        let (prompt, first_time) = match self.read(vault, |workspace, _, scope| {
            self.decide_resolve(workspace, scope, &call, reference)
        })? {
            Decided::Value(value) => return Ok(value),
            Decided::Ask { prompt, time } => (prompt, time),
        };
        let unapproved = match self.approver.ask(&prompt) {
            // Offered no remembering, so a wish to is ignored.
            Approval::Allow { .. } => None,
            Approval::Deny { .. } => Some(Unapproved::Denied),
            Approval::Unanswered => Some(Unapproved::Unanswered),
            Approval::NoApprover => Some(Unapproved::NoApprover),
        };
        if let Some(unapproved) = unapproved {
            let time = vault
                .read(|workspace, _| workspace.now().unix_seconds())
                .unwrap_or(first_time);
            self.audit_refused_answer(&prompt, &call, time, unapproved.reason());
            return Err(GatewayError::NotApproved(unapproved));
        }
        let handed = self.read(vault, |workspace, _, scope| {
            let entry = self.lookup(workspace, scope, &call, reference)?.entry;
            let item = Some((entry.id(), entry.title()));
            let mut record = self.record(workspace, scope.pairing(), &call, item, None);
            record.decided_by = Some(DecidingRule::AlwaysAsk);
            record.reason = Some("allowed once at a prompt".to_owned());
            self.audit.record(record);
            Ok(password(entry))
        });
        // The user allowed it, but the value can't be handed out: log the answer as a refusal,
        // with why, so the log never shows an allow that handed out nothing.
        let unhanded = match &handed {
            Err(GatewayError::Locked) => Some(
                "allowed once at a prompt, but keefast was locked before the value was handed out",
            ),
            Err(GatewayError::Unauthorized) => Some(
                "allowed once at a prompt, but the pairing was revoked before the value was \
                 handed out",
            ),
            _ => None,
        };
        if let Some(reason) = unhanded {
            self.audit_refused_answer(&prompt, &call, first_time, reason);
        }
        handed
    }

    /// The first look at a resolve: the Entry, if the pairing reaches it as an item, and what
    /// the one decision says of it.
    fn decide_resolve(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        call: &Call<'_>,
        reference: &str,
    ) -> Result<Decided, GatewayError> {
        let pairing = scope.pairing();
        let readable = self.lookup(workspace, scope, call, reference)?;
        let entry = readable.entry;
        let decision =
            decision::decide(scope, entry.id(), &decision::Use::Resolve, workspace.now());
        let item = Some((entry.id(), entry.title()));
        match decision.verdict {
            Verdict::Allow => {
                let mut record = self.record(workspace, pairing, call, item, None);
                record.decided_by = Some(decision.by);
                self.audit.record(record);
                Ok(Decided::Value(password(entry)))
            }
            // Only Always ask asks about a resolve: the Standing approval of the pairing's
            // Groups answers every other one first.
            Verdict::Ask { .. } => {
                let reference = format!("{}#password", readable.path);
                Ok(Decided::Ask {
                    prompt: Box::new(AgentPrompt {
                        pairing: pairing.name().to_owned(),
                        entry_uuid: entry.id().to_hex(),
                        entry_title: entry.title().to_owned(),
                        command: vec![RESOLVE.to_owned(), reference.clone()],
                        reference,
                        program: RESOLVE.to_owned(),
                        can_remember: false,
                        host: None,
                        reveal: false,
                        always_ask: decision.by == DecidingRule::AlwaysAsk,
                        resolve: true,
                        claimed_for: call.claimed_for.and_then(ClaimedFor::capped),
                    }),
                    time: workspace.now().unix_seconds(),
                })
            }
            // Not reached for an Entry the pairing reaches, which its Groups' Standing approval
            // covers; refused as unapproved all the same, rather than handed out.
            Verdict::Deny => {
                let mut record = self.record(workspace, pairing, call, item, Some("denied"));
                record.decided_by = Some(decision.by);
                self.audit.record(record);
                Err(GatewayError::NotApproved(Unapproved::Denied))
            }
        }
    }

    /// The Entry the item `reference` names, if the pairing reaches it and it maps to an item;
    /// otherwise the resolve is audited and refused as not found, as for an Entry that doesn't
    /// exist.
    fn lookup<'s, 'v>(
        &self,
        workspace: &Workspace,
        scope: &'s PairingScope<'v>,
        call: &Call<'_>,
        reference: &str,
    ) -> Result<&'s Readable<'v>, GatewayError> {
        let readable = EntryId::from_hex(reference)
            .and_then(|id| scope.entry(id))
            .filter(|readable| gateway_item(readable.entry).is_some());
        readable.ok_or_else(|| {
            self.audit(workspace, scope.pairing(), call, None, Some("not found"));
            GatewayError::NotFound
        })
    }

    /// Audits a resolve refused at or after its prompt, for `reason`, as decided by Always ask,
    /// with the pairing and the Entry as the prompt names them, since the pairing may be gone by
    /// then.
    fn audit_refused_answer(&self, prompt: &AgentPrompt, call: &Call<'_>, time: i64, reason: &str) {
        self.audit.record(AuditRecord {
            time,
            pairing: prompt.pairing.clone(),
            pairing_id: self.pairing.as_str().to_owned(),
            kind: PairingKind::Gateway,
            action: call.action,
            entry: Some(AuditEntry {
                uuid: prompt.entry_uuid.clone(),
                title: prompt.entry_title.clone(),
            }),
            program: None,
            method: None,
            host: None,
            field: None,
            outcome: AuditOutcome::Denied,
            reason: Some(reason.to_owned()),
            decided_by: Some(DecidingRule::AlwaysAsk),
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

/// The value a resolve hands out: the Entry's password, whichever field was asked for.
fn password(entry: &keefast_core::Entry) -> SecretString {
    SecretString::from(entry.password().expose_secret().to_owned())
}
