//! Agents creating secrets (ADR 0012 "Agents create secrets", ADR 0016 "Writes are narrow
//! unless the user widens them"): `create_entry`, whose password keefast can generate and never
//! returns, and `store`, which sets one field from a value the Agent piped to `keefast-agent
//! store`, so a secret it mints never passes through its context.
//!
//! Only an Agent pairing with the create right writes. It writes Entries directly in its own
//! subgroup, unasked, as it always did; with "may write in its scope" too, it also creates
//! Entries in any Group of its Pairing scope and changes fields of any Entry it reads, never one
//! Hidden from Agents, in the Recycle Bin or outside its scope, which it is told of as of one
//! that doesn't exist, and nowhere under the Agent group but its own subgroup, where only the
//! pairing whose subgroup it is writes ([`PairingScope::may_write`]). Each write is decided by the
//! write decision ([`crate::decision`]): Always ask asks, wherever the Entry is; a Standing
//! approval lets a write outside the own subgroup run unattended, unless it would push a
//! version out of the Entry's history; otherwise the Default agent policy asks or denies. A
//! write that asks lets go of the Workspace while the Approver is asked, then looks at the
//! Vault afresh, so a switch turned off, a lock or a revoke meanwhile writes nothing, and a
//! write the user allowed is written only while the Entry's title and Group path are what the
//! prompt showed and it drops no more history than the prompt said; any other edit the user made
//! meanwhile stays in the Entry's history beneath it.
//!
//! Agents never delete, move or rename. A changed Entry goes through the Workspace's ordinary
//! edit, so its previous version stays in its history for the user to see and restore, and only
//! the field asked for changes; nothing is written to an Entry's custom data, whose writes skip
//! history. Outside its own subgroup, a pairing never changes where an Entry is for, its URL or
//! another URL KeePassXC keeps for it, which browser filling and Gateways read to choose where
//! its password goes (decided 2026-12-18 on #223). A title or a new field's name it writes is
//! one line of printable text ([`crate::names`]), and a value at most [`MAX_VALUE`] bytes;
//! outside its own subgroup, a new name also may not read like one already there.
//! Every write, and every refused one, is audited with the Entry, or what the pairing named
//! when there is none, the field's name, why, and the rule that decided it, never its value.

use std::collections::BTreeMap;

use keefast_core::{
    CustomField, EntryFields, EntryId, GroupId, HistoryLoss, PasswordRecipe, names_a_website,
};
use keefast_workspace::{EditVaultError, VaultId, Workspace};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    AgentError, AgentReply, AgentSession, NEEDS_NEW_SUBGROUP, SecretReference, VaultAccess,
};
use crate::approver::{
    AgentPrompt, Approval, MAX_SHOWN_REFERENCE, MAX_SHOWN_TITLE, WritePrompt, one_line,
};
use crate::audit::{AuditAction, AuditEntry, AuditOutcome, AuditRecord, DecidingRule};
use crate::decision::{self, Verdict, Written};
use crate::names;
use crate::scope::{Lookup, PairingScope, WHOLE_VAULT, group_path, hidden_group};
use crate::store::MAX_VALUE;
use crate::{AgentPairing, PairingKind};

/// The most custom fields one `create_entry` sets, so that its prompt can list each by name.
pub const MAX_FIELDS: usize = 32;

/// The Entry's own fields, by the names a Secret reference gives them: a custom field may not
/// read like one.
const OWN_FIELDS: [&str; 5] = ["password", "username", "url", "notes", "title"];

/// What `create_entry` makes: an Entry with this title in the pairing's own subgroup, or in the
/// Group it names.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CreateEntry {
    pub title: String,
    /// The Group to create it in, by its path from the root Group (`/` for the root Group
    /// itself) or its UUID: one the pairing reaches, and other than its own subgroup only if it
    /// may write in its scope. Its own subgroup when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub username: String,
    pub url: String,
    pub tags: Vec<String>,
    /// Custom fields by name, [`MAX_FIELDS`] at most. They aren't secret, and are stored
    /// unprotected: a secret goes in with a generated password or `keefast-agent store`, never
    /// through the Agent's context.
    pub fields: BTreeMap<String, String>,
    /// How keefast generates the password, if it does. It is never returned.
    #[serde(default, with = "recipe")]
    pub password: Option<PasswordRecipe>,
}

/// What `keefast-agent store` asks: to set the field `reference` names to `value`. Its `Debug`
/// hides the value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreSecret {
    /// A Secret reference in the pairing's own subgroup, such as `Agents/claude/Fly.io#token`.
    pub reference: String,
    value: Zeroizing<String>,
}

impl StoreSecret {
    pub fn new(reference: String, value: Zeroizing<String>) -> Self {
        Self { reference, value }
    }

    pub fn value(&self) -> &str {
        &self.value
    }
}

impl std::fmt::Debug for StoreSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreSecret")
            .field("reference", &self.reference)
            .finish_non_exhaustive()
    }
}

/// The Entry a write made or changed: how to name it, and whether it is new.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrittenEntry {
    pub reference: SecretReference,
    pub created: bool,
}

/// A field `store` sets, by the name its Secret reference ends in.
enum Field {
    Password,
    Username,
    Url,
    Custom(String),
}

impl Field {
    /// The field `name` means, or why no field may be called that. Notes and the title aren't
    /// fields a Secret reference reaches, so they can't be set either, and KeePass's own names
    /// for the standard fields would shadow them. A new custom field's name must be one a
    /// pairing may write ([`names::refusal`]); `new` is false for a custom field the Entry has
    /// already, which is reached by its exact name, whatever it is.
    fn named(name: &str, new: bool) -> Result<Self, String> {
        let lower = name.to_lowercase();
        match lower.as_str() {
            "notes" => Err("Agents can't set an Entry's notes".to_owned()),
            "title" => Err(
                "the title is the last step of the Entry's path, before #: store sets a field"
                    .to_owned(),
            ),
            "password" | "username" | "url" if name != lower => {
                Err(format!("write the field as #{lower}"))
            }
            "password" => Ok(Self::Password),
            "username" => Ok(Self::Username),
            "url" => Ok(Self::Url),
            _ => {
                if let Some(why) = names::refusal(name).filter(|_| new) {
                    return Err(format!("the field's name won't do: {why}"));
                }
                Ok(Self::Custom(name.to_owned()))
            }
        }
    }

    /// Whether it says where the Entry is for, as browser filling and Gateways read it.
    fn names_a_website(&self) -> bool {
        match self {
            Self::Url => true,
            Self::Custom(name) => names_a_website(name),
            Self::Password | Self::Username => false,
        }
    }

    /// `fields` with this field set to `value`. A custom field keeps its place, and is protected
    /// from now on, as a value an Agent stores is a secret.
    fn set(&self, fields: &mut EntryFields, value: &str) {
        match self {
            Self::Password => fields.password = SecretString::from(value.to_owned()),
            Self::Username => fields.username = value.to_owned(),
            Self::Url => fields.url = value.to_owned(),
            Self::Custom(name) => {
                let value = SecretString::from(value.to_owned());
                match fields.custom_fields.iter_mut().find(|f| &f.name == name) {
                    Some(field) => {
                        field.value = value;
                        field.protected = true;
                    }
                    None => fields.custom_fields.push(CustomField {
                        name: name.clone(),
                        value,
                        protected: true,
                    }),
                }
            }
        }
    }
}

/// Where a write goes, as one look at the Vault found it.
enum Target {
    Existing {
        id: EntryId,
        path: String,
        fields: EntryFields,
        /// Whether it is directly in the pairing's own subgroup.
        own: bool,
    },
    New {
        group: GroupId,
        /// The Group's path from the root Group, as [`crate::ReachedGroup::path`] has it.
        group_path: String,
        title: String,
        path: String,
        /// Whether the Group is the pairing's own subgroup.
        own: bool,
    },
}

impl Target {
    fn written(&self) -> Written {
        match self {
            Self::Existing { id, .. } => Written::Entry(*id),
            Self::New { group, .. } => Written::NewIn(*group),
        }
    }

    fn own(&self) -> bool {
        match self {
            Self::Existing { own, .. } | Self::New { own, .. } => *own,
        }
    }

    fn path(&self) -> &str {
        match self {
            Self::Existing { path, .. } | Self::New { path, .. } => path,
        }
    }

    /// The Entry it changes, for the audit log: none for a new one.
    fn audited(&self) -> Option<(EntryId, &str)> {
        match self {
            Self::Existing { id, fields, .. } => Some((*id, fields.title.as_str())),
            Self::New { .. } => None,
        }
    }

    /// The Entry as the audit log names it: by its UUID and title, or a new one by its path,
    /// with no UUID.
    fn audit_entry(&self) -> AuditEntry {
        match self.audited() {
            Some((id, title)) => AuditEntry {
                uuid: id.to_hex(),
                title: title.to_owned(),
            },
            None => AuditEntry::named(self.path()).unwrap_or(AuditEntry {
                uuid: String::new(),
                title: String::new(),
            }),
        }
    }
}

/// The path of a new Entry titled `title` in the Group at `group_path`.
fn path_in(group_path: &str, title: &str) -> String {
    if group_path.is_empty() {
        title.to_owned()
    } else {
        format!("{group_path}/{title}")
    }
}

/// One write, as the audit log records it: its action, the field a `store` sets, what the
/// pairing named, and, on the look after the user was asked, the prompt they allowed it at.
#[derive(Clone, Copy)]
struct Write<'a> {
    action: AuditAction,
    field: Option<&'a str>,
    /// The Entry, or the Group and title, the pairing named: the log's name for a write that
    /// finds no Entry.
    named: &'a str,
    /// What the pairing asked to write, as it wrote it: the Secret reference of a `store`.
    reference: &'a str,
    answered: Option<&'a WriteAsking>,
}

/// Why a write is refused, as the log records it: the Entry it would have changed, if one was
/// found, why, in words that never hold a value, and the rule that refused it, if one did.
struct Refusal<'r> {
    entry: Option<(EntryId, &'r str)>,
    reason: &'r str,
    by: Option<DecidingRule>,
}

impl<'r> Refusal<'r> {
    fn of(reason: &'r str) -> Self {
        Self {
            entry: None,
            reason,
            by: None,
        }
    }

    fn on(self, entry: Option<(EntryId, &'r str)>) -> Self {
        Self { entry, ..self }
    }
}

/// What one look at the Vault made of a write: written, or to be asked about first.
enum Step {
    Done(AgentReply),
    Ask(Box<WriteAsking>),
}

/// A write the Approver must be asked about, as the first look at the Vault found it.
struct WriteAsking {
    prompt: AgentPrompt,
    written: Written,
    /// The path the prompt showed it at, whole: the Entry's, or the new one's in its Group.
    path: String,
    /// What the prompt said it pushes out of the Entry's history.
    loss: HistoryLoss,
    /// The Entry as the log names it, by its title whole: the prompt shows it cut short.
    entry: AuditEntry,
    /// The rule the answer is logged under.
    by: DecidingRule,
    /// The Workspace's time then, for the log if the Vault locks meanwhile.
    time: i64,
}

/// What the write decision, with the user's answer if they were asked, says of a write.
enum Decided {
    Write(Allowed),
    Ask(Box<WriteAsking>),
}

/// What an allowed write is logged with: the rule that decided it, and a reason when the user
/// allowed it at a prompt.
#[derive(Clone, Copy)]
struct Allowed {
    by: Option<DecidingRule>,
    reason: Option<&'static str>,
}

impl AgentSession {
    pub(super) fn create_entry(
        &self,
        vault: &impl VaultAccess,
        request: CreateEntry,
    ) -> Result<AgentReply, AgentError> {
        let named = match request.group.as_deref().filter(|group| !group.is_empty()) {
            Some(WHOLE_VAULT) | None => request.title.clone(),
            Some(group) => format!("{group}/{}", request.title),
        };
        let write = Write {
            action: AuditAction::Create,
            field: None,
            named: &named,
            reference: &named,
            answered: None,
        };
        self.write_in_steps(vault, &write, |workspace, id, write| {
            self.create_in(workspace, id, &request, write)
        })
    }

    pub(super) fn store(
        &self,
        vault: &impl VaultAccess,
        request: StoreSecret,
    ) -> Result<AgentReply, AgentError> {
        let (named, field) = request
            .reference
            .rsplit_once('#')
            .unwrap_or((request.reference.as_str(), ""));
        let write = Write {
            action: AuditAction::Store,
            field: Some(field),
            named,
            reference: &request.reference,
            answered: None,
        };
        self.write_in_steps(vault, &write, |workspace, id, write| {
            self.store_in(workspace, id, &request, write)
        })
    }

    /// A write, in up to three steps, as a use goes: decide it, holding the Workspace, and write
    /// it at once if it is allowed; otherwise ask the Approver, without the Workspace; then,
    /// holding it again, look at the Vault afresh, since the pairing, its switch, the Entry or
    /// the time may have changed meanwhile, and write what the user allowed if it is still the
    /// write they were shown, never deciding it afresh. Every refusal on that last look is
    /// logged as an allow that came to nothing, and why.
    fn write_in_steps(
        &self,
        vault: &impl VaultAccess,
        write: &Write<'_>,
        step: impl Fn(&mut Workspace, VaultId, &Write<'_>) -> Result<Step, AgentError>,
    ) -> Result<AgentReply, AgentError> {
        let asking = match vault
            .edit(|workspace, id| step(workspace, id, write))
            .unwrap_or(Err(AgentError::Locked))?
        {
            Step::Done(reply) => return Ok(reply),
            Step::Ask(asking) => asking,
        };
        self.ask_write(vault, &asking, write)?;
        let answered = Write {
            answered: Some(&asking),
            ..*write
        };
        let (reason, refusal) = match vault.edit(|workspace, id| step(workspace, id, &answered)) {
            Some(Ok(Step::Done(reply))) => return Ok(reply),
            // Answered, a write is written or refused, never asked about again.
            Some(Ok(Step::Ask(_))) => (
                "allowed once at a prompt, but the Vault changed before it was written",
                AgentError::ChangedWhileAsked(asking.prompt.reference.clone()),
            ),
            Some(Err(AgentError::NotPaired)) => (
                "allowed once at a prompt, but the pairing was revoked before it was written",
                AgentError::NotPaired,
            ),
            Some(Err(AgentError::Locked)) | None => (
                "allowed once at a prompt, but keefast was locked before it was written",
                AgentError::Locked,
            ),
            // Logged where it was refused.
            Some(Err(error)) => return Err(error),
        };
        self.audit_answer(&asking, write, asking.time, reason);
        Err(refusal)
    }

    /// Asks the Approver about a write. An allow is logged once it is written; a refusal now,
    /// and it refuses the write.
    fn ask_write(
        &self,
        vault: &impl VaultAccess,
        asking: &WriteAsking,
        write: &Write<'_>,
    ) -> Result<(), AgentError> {
        let reference = asking.prompt.reference.clone();
        let (reason, refusal) = match self.ask_approver(&asking.prompt) {
            // Offered no remembering, so a wish to is ignored.
            Some(Approval::Allow { .. }) => return Ok(()),
            Some(Approval::Deny { .. }) => (
                "denied once at a prompt",
                AgentError::WriteDenied(reference),
            ),
            Some(Approval::Unanswered) => (
                "nobody answered the prompt in time",
                AgentError::WriteUnanswered(reference),
            ),
            None => (super::NOT_ASKED, AgentError::TooManyWaiting(reference)),
            Some(Approval::NoApprover) => (
                "no Approver to ask",
                AgentError::WriteNeedsApprover {
                    reference,
                    always_ask: asking.by == DecidingRule::AlwaysAsk,
                    drops_history: asking.loss.drops(),
                },
            ),
        };
        let time = vault
            .read(|workspace, _| workspace.now().unix_seconds())
            .unwrap_or(asking.time);
        self.audit_answer(asking, write, time, reason);
        Err(refusal)
    }

    /// Logs a write refused at or after its prompt, for `reason`, by the rule it was asked
    /// under, with the pairing and the Entry as the prompt names them, since the pairing may be
    /// gone by then.
    fn audit_answer(&self, asking: &WriteAsking, write: &Write<'_>, time: i64, reason: &str) {
        self.audit.record(AuditRecord {
            time,
            pairing: asking.prompt.pairing.clone(),
            pairing_id: self.pairing().as_str().to_owned(),
            kind: PairingKind::Agent,
            action: write.action,
            entry: Some(asking.entry.clone()),
            program: None,
            method: None,
            host: None,
            field: write.field.map(audited_field),
            outcome: AuditOutcome::Denied,
            reason: Some(reason.to_owned()),
            decided_by: Some(asking.by),
            claimed_for: None,
            tool: None,
            source: None,
            approver: None,
        });
    }

    fn create_in(
        &self,
        workspace: &mut Workspace,
        id: VaultId,
        request: &CreateEntry,
        write: &Write<'_>,
    ) -> Result<Step, AgentError> {
        let (pairing, target, password, allowed) = {
            let scope = PairingScope::open(workspace, id, self.pairing(), PairingKind::Agent)?;
            let pairing = scope.pairing();
            self.writer(workspace, &scope, write)?;
            let bad = |message: String| self.refuse_bad(workspace, pairing, write, None, message);
            // Trimmed, as it always was, then held to what a pairing may write.
            let title = request.title.trim();
            if title.is_empty() {
                return Err(bad("the Entry needs a title".to_owned()));
            }
            if let Some(why) = names::refusal(title) {
                return Err(bad(format!("the title won't do: {why}")));
            }
            if names::has_slash(title) {
                return Err(bad(
                    "a title can't have / in it, nor a character that reads as one: / separates \
                     the steps of a Secret reference's path. Name the Group the Entry goes in \
                     with group"
                        .to_owned(),
                ));
            }
            if request.fields.len() > MAX_FIELDS {
                return Err(bad(format!(
                    "an Entry an Agent creates has at most {MAX_FIELDS} custom fields"
                )));
            }
            for name in request.fields.keys() {
                check_custom_field(name).map_err(&bad)?;
            }
            if request.tags.len() > MAX_FIELDS {
                return Err(bad(format!(
                    "an Entry an Agent creates has at most {MAX_FIELDS} tags"
                )));
            }
            let mut values = [&request.username, &request.url]
                .into_iter()
                .chain(&request.tags)
                .chain(request.fields.values());
            if values.any(|value| value.len() > MAX_VALUE) {
                return Err(bad(too_long()));
            }
            let target = self.create_target(workspace, &scope, request, title, write)?;
            // Outside its own subgroup, no name it makes reads like another there.
            if !target.own() {
                for (at, name) in request.fields.keys().enumerate() {
                    let others = request.fields.keys().skip(at + 1).map(String::as_str);
                    if let Some(why) = reads_like_another(name, others) {
                        return Err(bad(why));
                    }
                }
            }
            self.still_as_shown(workspace, &scope, write, &target)?;
            self.check_new_title(workspace, &scope, write, &target)?;
            // Generated before anything is asked, so a recipe that can't make one fails first.
            let password = match &request.password {
                Some(recipe) => recipe
                    .generate()
                    .map_err(|error| bad(format!("the password can't be made: {error}")))?,
                None => SecretString::from(String::new()),
            };
            if password.expose_secret().len() > MAX_VALUE {
                return Err(bad(too_long()));
            }
            let fields = created_fields(request);
            let allowed = match self.decide_write(
                workspace,
                &scope,
                write,
                &target,
                HistoryLoss::default(),
                fields,
            )? {
                Decided::Ask(asking) => return Ok(Step::Ask(asking)),
                Decided::Write(allowed) => allowed,
            };
            (pairing.clone(), target, password, allowed)
        };
        let Target::New {
            group, title, path, ..
        } = target
        else {
            unreachable!("create_entry only creates");
        };
        let fields = EntryFields {
            title,
            username: request.username.clone(),
            password,
            url: request.url.clone(),
            tags: request.tags.clone(),
            custom_fields: request
                .fields
                .iter()
                .map(|(name, value)| CustomField {
                    name: name.clone(),
                    value: SecretString::from(value.clone()),
                    protected: false,
                })
                .collect(),
            ..EntryFields::default()
        };
        let created = workspace.create_entry(id, group, &fields);
        let entry = self.edited(workspace, &pairing, write, None, created)?;
        self.audit_allowed(
            workspace,
            &pairing,
            write,
            Some((entry, &fields.title)),
            allowed,
        );
        Ok(Step::Done(AgentReply::Written(WrittenEntry {
            reference: SecretReference {
                uuid: entry.to_hex(),
                path,
            },
            created: true,
        })))
    }

    /// Where `create_entry` puts its Entry: the pairing's own subgroup, unless it names a Group
    /// it may write in.
    fn create_target(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        request: &CreateEntry,
        title: &str,
        write: &Write<'_>,
    ) -> Result<Target, AgentError> {
        let pairing = scope.pairing();
        let refuse = |reason: &str, error: AgentError| {
            self.refuse(workspace, pairing, write, Refusal::of(reason), error)
        };
        let Some(name) = request.group.as_deref().filter(|name| !name.is_empty()) else {
            // Its own subgroup has left the Agent group: name where the Entry would have gone,
            // unless it is Hidden from Agents, whose path no pairing is told.
            let own = scope.own_path().ok_or_else(|| {
                // One that needs a new subgroup isn't told where the Group it was made with
                // is: an earlier pairing holds it now (#270).
                let at = group_path(scope.vault(), pairing.group())
                    .filter(|path| !path.is_empty())
                    .filter(|_| !hidden_group(scope.vault(), scope.settings(), pairing.group()))
                    .filter(|_| pairing.needs_new_subgroup().is_none())
                    .unwrap_or_else(|| pairing.name().to_owned());
                let reason = match pairing.needs_new_subgroup() {
                    Some(_) => NEEDS_NEW_SUBGROUP,
                    None => "the pairing's own subgroup is gone, recycled or Hidden from Agents",
                };
                refuse(reason, AgentError::NotOwnEntry(format!("{at}/{title}")))
            })?;
            return Ok(Target::New {
                group: pairing.group(),
                group_path: own.trim_end_matches('/').to_owned(),
                title: title.to_owned(),
                path: format!("{own}{title}"),
                own: true,
            });
        };
        let shown = one_line(name, MAX_SHOWN_REFERENCE);
        let outside = || refuse(OUTSIDE, AgentError::NotOwnEntry(format!("{shown}/{title}")));
        match scope.group(name) {
            Ok(group) if scope.may_write(group.own, group.others) => Ok(Target::New {
                group: group.id,
                group_path: group.path.clone(),
                title: title.to_owned(),
                path: path_in(&group.path, title),
                own: group.own,
            }),
            Ok(_) if scope.writes_in_scope() => Err(refuse(OTHERS, others(name))),
            Ok(_) => Err(outside()),
            // A pairing that writes only in its own subgroup is told the same of a Group it
            // can't reach as of one it reaches, so it learns nothing of what its scope leaves
            // out.
            Err(_) if !scope.writes_in_scope() => Err(outside()),
            Err(Lookup::Unknown) => Err(refuse(
                "no such Group",
                AgentError::UnknownGroup(shown.clone()),
            )),
            Err(Lookup::Ambiguous) => Err(refuse(
                "more than one Group is at that path",
                AgentError::AmbiguousGroup(shown.clone()),
            )),
        }
    }

    /// Refuses a new Entry whose path an Entry the pairing reads has already, as
    /// [`EntryExists`](AgentError::EntryExists) at that Entry's path; outside its own subgroup,
    /// also one whose title reads like that of an Entry it reads in the same Group
    /// ([`names::read_alike`]).
    fn check_new_title(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        write: &Write<'_>,
        target: &Target,
    ) -> Result<(), AgentError> {
        let Target::New {
            group, title, own, ..
        } = target
        else {
            return Ok(());
        };
        let in_group = scope
            .vault()
            .group(*group)
            .into_iter()
            .flat_map(|group| group.entries())
            .filter(|entry| !own && names::read_alike(entry.title(), title))
            .find_map(|entry| scope.entry(entry.id()));
        let same_path = || {
            scope
                .entries()
                .iter()
                .find(|known| known.path == target.path())
        };
        match in_group.or_else(same_path) {
            Some(known) => Err(self.refuse(
                workspace,
                scope.pairing(),
                write,
                Refusal::of("an Entry of that title, or one that reads the same, is there"),
                AgentError::EntryExists(known.path.clone()),
            )),
            None => Ok(()),
        }
    }

    fn store_in(
        &self,
        workspace: &mut Workspace,
        id: VaultId,
        request: &StoreSecret,
        write: &Write<'_>,
    ) -> Result<Step, AgentError> {
        let reference = request.reference.as_str();
        let (pairing, target, field, changed, allowed) = {
            let scope = PairingScope::open(workspace, id, self.pairing(), PairingKind::Agent)?;
            let pairing = scope.pairing();
            self.writer(workspace, &scope, write)?;
            let Some((name, field_name)) = reference
                .rsplit_once('#')
                .filter(|(_, field)| !field.is_empty())
            else {
                return Err(self.refuse(
                    workspace,
                    pairing,
                    write,
                    Refusal::of("the reference names no field"),
                    AgentError::NoField(one_line(reference, MAX_SHOWN_REFERENCE)),
                ));
            };
            let target = self.target(workspace, &scope, reference, name, write)?;
            self.still_as_shown(workspace, &scope, write, &target)?;
            self.check_new_title(workspace, &scope, write, &target)?;
            let bad = |message: String| {
                self.refuse_bad(workspace, pairing, write, target.audited(), message)
            };
            // A custom field the Entry has is reached by its exact name; a new one's name is one a
            // pairing may write, and, outside its own subgroup, reads like none the Entry has.
            let existing = match &target {
                Target::Existing { fields, .. } => {
                    let names = fields.custom_fields.iter().map(|f| f.name.as_str());
                    names.collect::<Vec<_>>()
                }
                Target::New { .. } => Vec::new(),
            };
            let new = !existing.contains(&field_name);
            let field = Field::named(field_name, new).map_err(&bad)?;
            if new
                && !target.own()
                && matches!(field, Field::Custom(_))
                && let Some(why) = reads_like_another(field_name, existing.iter().copied())
            {
                return Err(bad(why));
            }
            let value = request.value();
            if value.is_empty() {
                return Err(bad(
                    "there is nothing to store: the value is empty".to_owned()
                ));
            }
            if value.len() > MAX_VALUE {
                return Err(bad(too_long()));
            }
            let (changed, loss) = match &target {
                Target::Existing {
                    id: entry,
                    path,
                    fields,
                    own,
                } => {
                    if !own && field.names_a_website() {
                        return Err(bad(format!(
                            "an Agent changes where an Entry is for, its url and the other URLs \
                             KeePassXC keeps in KP2A_URL fields, only in its own subgroup: the \
                             user changes where {} is for in keefast",
                            one_line(path, MAX_SHOWN_REFERENCE)
                        )));
                    }
                    let mut changed = fields.clone();
                    field.set(&mut changed, value);
                    // What the change drops, so any prompt shown says so; it asks for that alone
                    // only outside the own subgroup ([`decide_write`](crate::decision)).
                    let loss = scope
                        .vault()
                        .update_history_loss(*entry, &changed)
                        .unwrap_or(HistoryLoss {
                            dropped: 0,
                            replaced_lost: true,
                        });
                    (Some(changed), loss)
                }
                Target::New { .. } => (None, HistoryLoss::default()),
            };
            let fields = vec![field_name.to_owned()];
            let allowed =
                match self.decide_write(workspace, &scope, write, &target, loss, fields)? {
                    Decided::Ask(asking) => return Ok(Step::Ask(asking)),
                    Decided::Write(allowed) => allowed,
                };
            (pairing.clone(), target, field, changed, allowed)
        };
        let (entry, title, path, created) = match (target, changed) {
            (
                Target::Existing {
                    id: entry, path, ..
                },
                Some(fields),
            ) => {
                let updated = workspace.update_entry(id, entry, &fields);
                self.edited(
                    workspace,
                    &pairing,
                    write,
                    Some((entry, &fields.title)),
                    updated,
                )?;
                (entry, fields.title, path, false)
            }
            (
                Target::New {
                    group, title, path, ..
                },
                _,
            ) => {
                let mut fields = EntryFields {
                    title,
                    ..EntryFields::default()
                };
                field.set(&mut fields, request.value());
                let created = workspace.create_entry(id, group, &fields);
                let entry = self.edited(workspace, &pairing, write, None, created)?;
                (entry, fields.title, path, true)
            }
            (Target::Existing { .. }, None) => unreachable!("a change has its fields"),
        };
        self.audit_allowed(workspace, &pairing, write, Some((entry, &title)), allowed);
        Ok(Step::Done(AgentReply::Written(WrittenEntry {
            reference: SecretReference {
                uuid: entry.to_hex(),
                path,
            },
            created,
        })))
    }

    /// The Entry a `store` writes: the one `name` matches among those the pairing reads, if it
    /// may write it, or else a new one at `name`, a path to a Group it may write in. A pairing
    /// that writes in its scope finds no Group the same way it finds no Entry, so a Group it
    /// can't reach is told apart from none.
    fn target(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        reference: &str,
        name: &str,
        write: &Write<'_>,
    ) -> Result<Target, AgentError> {
        let pairing = scope.pairing();
        let refuse = |refusal: Refusal<'_>, error: AgentError| {
            self.refuse(workspace, pairing, write, refusal, error)
        };
        // What the pairing named, as its errors echo it.
        let shown = || one_line(reference, MAX_SHOWN_REFERENCE);
        let outside = |entry: Option<(EntryId, &str)>| {
            refuse(
                Refusal::of(OUTSIDE).on(entry),
                AgentError::NotOwnEntry(shown()),
            )
        };
        match scope.find(name) {
            Ok(found) if scope.may_write(found.own, found.others) => Ok(Target::Existing {
                id: found.entry.id(),
                path: found.path.clone(),
                fields: EntryFields::from(found.entry),
                own: found.own,
            }),
            Ok(found) if scope.writes_in_scope() => Err(refuse(
                Refusal::of(OTHERS).on(Some((found.entry.id(), found.entry.title()))),
                others(&found.path),
            )),
            Ok(found) => Err(outside(Some((found.entry.id(), found.entry.title())))),
            Err(Lookup::Ambiguous) => Err(refuse(
                Refusal::of("more than one Entry is at that path"),
                AgentError::AmbiguousReference(shown()),
            )),
            Err(Lookup::Unknown) if EntryId::from_hex(name).is_some() => Err(refuse(
                Refusal::of(NOT_REACHED),
                AgentError::UnknownReference(shown()),
            )),
            Err(Lookup::Unknown) => {
                if let Some(title) = scope.new_title(name) {
                    let own = scope.own_path().unwrap_or_default();
                    return self
                        .new_title(workspace, pairing, write, title, true)
                        .map(|()| Target::New {
                            group: pairing.group(),
                            group_path: own.trim_end_matches('/').to_owned(),
                            title: title.to_owned(),
                            path: name.to_owned(),
                            own: true,
                        });
                }
                if !scope.writes_in_scope() {
                    return Err(outside(None));
                }
                // Never creates a Group: only one the pairing reaches already takes the Entry.
                let (at, title) = name.rsplit_once('/').unwrap_or(("", name));
                match scope.group_at(at) {
                    Ok(group) if !scope.may_write(group.own, group.others) => {
                        Err(refuse(Refusal::of(OTHERS), others(&group.path)))
                    }
                    Ok(group) => self
                        .new_title(workspace, pairing, write, title, group.own)
                        .map(|()| Target::New {
                            group: group.id,
                            group_path: group.path.clone(),
                            title: title.to_owned(),
                            path: name.to_owned(),
                            own: group.own,
                        }),
                    Err(Lookup::Ambiguous) => Err(refuse(
                        Refusal::of("more than one Group is at that path"),
                        AgentError::AmbiguousReference(shown()),
                    )),
                    Err(Lookup::Unknown) => Err(refuse(
                        Refusal::of(NOT_REACHED),
                        AgentError::UnknownReference(shown()),
                    )),
                }
            }
        }
    }

    /// Refuses the title of a new Entry a `store` creates, unless it is one a pairing may write:
    /// in its own subgroup (`own`), one it could always write there, held only to one clean line
    /// ([`names::unclean`]).
    fn new_title(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        title: &str,
        own: bool,
    ) -> Result<(), AgentError> {
        let why = match own {
            true => names::unclean(title),
            false => names::refusal(title),
        };
        let message = if title.is_empty() {
            "the Entry needs a title".to_owned()
        } else if let Some(why) = why {
            format!("the title won't do: {why}")
        } else if names::has_slash(title) {
            "a title can't have a character that reads as /: / separates the steps of a Secret \
             reference's path"
                .to_owned()
        } else {
            return Ok(());
        };
        Err(self.refuse_bad(workspace, pairing, write, None, message))
    }

    /// Once the user was asked (`write.answered`), refuses `target` unless it is the Entry the
    /// prompt showed, by the same title and Group path, or a new one at that path. It runs once
    /// the target is found, after the writer's checks and, for `create_entry`, every check of
    /// the request itself, but before the rule for a new title, and for `store` before every
    /// check of its field and value, so that a rename meanwhile answers as one rather than as a
    /// title already taken.
    fn still_as_shown(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        write: &Write<'_>,
        target: &Target,
    ) -> Result<(), AgentError> {
        let Some(asked) = write.answered else {
            return Ok(());
        };
        let pairing = scope.pairing();
        // The Entry it was to change has left the pairing's reach: told of as unknown, as any
        // Entry it doesn't reach is.
        if let Written::Entry(entry) = asked.written
            && scope.entry(entry).is_none()
        {
            return Err(self.refuse(
                workspace,
                pairing,
                write,
                Refusal::of(NOT_REACHED),
                AgentError::UnknownReference(one_line(write.reference, MAX_SHOWN_REFERENCE)),
            ));
        }
        let written = target.written();
        let changed = if target.path() != asked.path
            || matches!(written, Written::NewIn(_)) != matches!(asked.written, Written::NewIn(_))
        {
            "the Entry's title or its Group's path was no longer what the prompt showed"
        } else if asked.written != written {
            "another Entry had taken its place"
        } else {
            return Ok(());
        };
        Err(self.refuse(
            workspace,
            pairing,
            write,
            Refusal::of(changed).on(target.audited()),
            AgentError::ChangedWhileAsked(target.path().to_owned()),
        ))
    }

    /// Decides a write of `target` that sets `fields`, by the write decision, `loss` saying what
    /// it pushes out of the Entry's history; or, once the user was asked (`write.answered`),
    /// writes it if it is still what they were shown, never deciding it afresh, so that an
    /// allowed change never turns into a create. A deny is logged and refuses it; an ask returns
    /// the prompt.
    fn decide_write(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        write: &Write<'_>,
        target: &Target,
        loss: HistoryLoss,
        fields: Vec<String>,
    ) -> Result<Decided, AgentError> {
        let written = target.written();
        let pairing = scope.pairing();
        let path = target.path().to_owned();
        if let Some(asked) = write.answered {
            self.still_as_shown(workspace, scope, write, target)?;
            if loss.exceeds(&asked.loss) {
                let refusal = Refusal::of(
                    "it would by then push more out of the Entry's history than the prompt said",
                )
                .on(target.audited());
                return Err(self.refuse(
                    workspace,
                    pairing,
                    write,
                    refusal,
                    AgentError::ChangedWhileAsked(path),
                ));
            }
            return Ok(Decided::Write(Allowed {
                by: Some(asked.by),
                reason: Some("allowed once at a prompt"),
            }));
        }
        let decision =
            decision::decide_write(scope, written, target.own(), loss.drops(), workspace.now());
        match decision.verdict {
            Verdict::Allow => Ok(Decided::Write(Allowed {
                by: decision.by,
                reason: None,
            })),
            Verdict::Deny => {
                let refusal = Refusal {
                    by: decision.by,
                    ..Refusal::of("denied").on(target.audited())
                };
                Err(self.refuse(
                    workspace,
                    pairing,
                    write,
                    refusal,
                    AgentError::WriteDenied(path),
                ))
            }
            Verdict::Ask { .. } => {
                let by = decision.by.unwrap_or(DecidingRule::Prompt);
                Ok(Decided::Ask(Box::new(WriteAsking {
                    prompt: write_prompt(pairing, write, target, fields, by, loss),
                    written,
                    path,
                    loss,
                    entry: target.audit_entry(),
                    by,
                    time: workspace.now().unix_seconds(),
                })))
            }
        }
    }

    /// Refuses, and audits, a write by a pairing without the create right.
    fn writer(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        write: &Write<'_>,
    ) -> Result<(), AgentError> {
        if scope.pairing().can_create() {
            return Ok(());
        }
        Err(self.refuse(
            workspace,
            scope.pairing(),
            write,
            Refusal::of("the pairing may not create Entries"),
            AgentError::NoCreateRight,
        ))
    }

    /// What the Workspace's write of an Entry came to: the Entry, or the write refused, and
    /// audited, unless keefast locked, which [`Self::write_in_steps`] logs.
    fn edited<T>(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        entry: Option<(EntryId, &str)>,
        edited: Result<T, EditVaultError>,
    ) -> Result<T, AgentError> {
        match edited {
            Ok(edited) => Ok(edited),
            Err(EditVaultError::VaultNotOpen) => Err(AgentError::Locked),
            Err(error) => Err(self.refuse_bad(workspace, pairing, write, entry, error.to_string())),
        }
    }

    /// Audits a write refused for `refusal`, and answers `error`.
    fn refuse(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        refusal: Refusal<'_>,
        error: AgentError,
    ) -> AgentError {
        self.audit_refused(workspace, pairing, write, refusal);
        error
    }

    /// Refuses a write as [`AgentError::BadEntry`], logging `message`, which says what keefast
    /// takes and never what was sent.
    fn refuse_bad(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        entry: Option<(EntryId, &str)>,
        message: String,
    ) -> AgentError {
        self.audit_refused(workspace, pairing, write, Refusal::of(&message).on(entry));
        AgentError::BadEntry(message)
    }

    /// Audits a write refused for `refusal`. Refused on the look after the user allowed it, it
    /// is logged as their allow come to nothing, under the rule they were asked by, and with the
    /// Entry they were shown when none is found.
    fn audit_refused(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        refusal: Refusal<'_>,
    ) {
        let mut record = self.write_record(workspace, pairing, write, refusal.entry, refusal.by);
        record.outcome = AuditOutcome::Denied;
        record.reason = Some(refusal.reason.to_owned());
        if let Some(asked) = write.answered {
            if refusal.entry.is_none() {
                record.entry = Some(asked.entry.clone());
            }
            record.reason = Some(format!(
                "allowed once at a prompt, but by the time it was written: {}",
                refusal.reason
            ));
            record.decided_by = Some(asked.by);
        }
        self.audit.record(record);
    }

    /// Audits a write to `entry` just made, with what allowed it.
    fn audit_allowed(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        entry: Option<(EntryId, &str)>,
        allowed: Allowed,
    ) {
        let mut record = self.write_record(workspace, pairing, write, entry, allowed.by);
        record.reason = allowed.reason.map(str::to_owned);
        self.audit.record(record);
    }

    /// The record of a write to `entry`, or of what the pairing named when no Entry is found,
    /// allowed by `by`.
    fn write_record(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        entry: Option<(EntryId, &str)>,
        by: Option<DecidingRule>,
    ) -> AuditRecord {
        let mut record = self.record(workspace, pairing, write.action, AuditOutcome::Allowed);
        record.entry = match entry {
            Some((id, title)) => Some(AuditEntry {
                uuid: id.to_hex(),
                title: title.to_owned(),
            }),
            None => AuditEntry::named(write.named),
        };
        record.field = write.field.map(audited_field);
        record.decided_by = by;
        record
    }
}

/// Why a write outside the pairing's own subgroup is refused when it may write only there.
const OUTSIDE: &str = "outside the pairing's own subgroup";
/// Why a write is refused anywhere in the Agent group but the pairing's own subgroup.
const OTHERS: &str = "in the Agent group, outside the pairing's own subgroup";
/// Why a write names an Entry or a Group the pairing doesn't reach.
const NOT_REACHED: &str = "no Entry or Group the pairing reaches is there";

/// The refusal of a write to `path`, in the Agent group outside the pairing's own subgroup: a
/// pairing may read there, so it is told why.
fn others(path: &str) -> AgentError {
    AgentError::BadEntry(format!(
        "{} is in the Agent group, where a pairing writes only in its own subgroup",
        one_line(path, MAX_SHOWN_REFERENCE)
    ))
}

/// A field's name as the audit log records it: one clean line, as the Entry's name beside it.
fn audited_field(name: &str) -> String {
    one_line(name, MAX_SHOWN_TITLE)
}

/// Why `name`, a new custom field's, is refused outside a pairing's own subgroup: it reads like
/// one of the Entry's own fields, or like one of `others`, told apart only as
/// [`names::read_alike`] can't tell. `None` when it reads like none of them.
fn reads_like_another<'n>(name: &str, mut others: impl Iterator<Item = &'n str>) -> Option<String> {
    if let Some(own) = OWN_FIELDS.iter().find(|own| names::read_alike(name, own)) {
        return Some(format!(
            "the field's name reads like {own}, one of the Entry's own fields"
        ));
    }
    others
        .find(|other| names::read_alike(name, other))
        .map(|other| {
            format!(
                "the field's name reads like that of another custom field, {}: name it apart",
                one_line(other, MAX_SHOWN_TITLE)
            )
        })
}

/// Why a value is refused as too long.
fn too_long() -> String {
    format!("a value is longer than {MAX_VALUE} bytes, which keefast doesn't store")
}

/// The prompt for a write of `target` that sets `fields`, asked under `by`: it names the Entry
/// changed, or the Group and title of the one created, the fields' names, never a value, and
/// whether it pushes a version out of the Entry's history, and can't be remembered.
fn write_prompt(
    pairing: &AgentPairing,
    write: &Write<'_>,
    target: &Target,
    fields: Vec<String>,
    by: DecidingRule,
    loss: HistoryLoss,
) -> AgentPrompt {
    let (entry_uuid, entry_title, new_in) = match target {
        Target::Existing { id, fields, .. } => (id.to_hex(), fields.title.as_str(), None),
        Target::New {
            group_path, title, ..
        } => {
            let at = if group_path.is_empty() {
                WHOLE_VAULT
            } else {
                group_path
            };
            (
                String::new(),
                title.as_str(),
                Some(one_line(at, MAX_SHOWN_REFERENCE)),
            )
        }
    };
    let action = write.action.as_str().to_owned();
    let reference = one_line(target.path(), MAX_SHOWN_REFERENCE);
    AgentPrompt {
        pairing: pairing.name().to_owned(),
        entry_uuid,
        entry_title: one_line(entry_title, MAX_SHOWN_TITLE),
        reference: reference.clone(),
        program: action.clone(),
        command: vec![action, reference],
        can_remember: false,
        host: None,
        reveal: false,
        always_ask: by == DecidingRule::AlwaysAsk,
        write: Some(WritePrompt {
            action: write.action,
            fields: fields.iter().map(|name| audited_field(name)).collect(),
            new_in,
            drops_history: loss.into(),
        }),
        resolve: false,
        claimed_for: None,
    }
}

/// The names of the fields `create_entry` sets, for its prompt.
fn created_fields(request: &CreateEntry) -> Vec<String> {
    let mut fields = vec!["title".to_owned()];
    if !request.username.is_empty() {
        fields.push("username".to_owned());
    }
    if request.password.is_some() {
        fields.push("password".to_owned());
    }
    if !request.url.is_empty() {
        fields.push("url".to_owned());
    }
    if !request.tags.is_empty() {
        fields.push("tags".to_owned());
    }
    fields.extend(request.fields.keys().cloned());
    fields
}

/// Why `create_entry` may not set a custom field called `name`, if it may not: one a Secret
/// reference can't reach, or a standard field's name.
fn check_custom_field(name: &str) -> Result<(), String> {
    match Field::named(name, true)? {
        Field::Custom(_) => Ok(()),
        _ => Err(format!(
            "{} is one of the Entry's own fields, not a custom field: set it by its own name",
            one_line(name, MAX_SHOWN_TITLE)
        )),
    }
}

/// A [`PasswordRecipe`] as JSON, for a `create_entry` the desktop app runs: `core` has no
/// serde of its own.
mod recipe {
    use keefast_core::{CharacterRecipe, PassphraseRecipe, PasswordRecipe};
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    enum Recipe {
        Characters {
            length: u32,
            lowercase: bool,
            uppercase: bool,
            digits: bool,
            symbols: bool,
            exclude_lookalikes: bool,
        },
        Passphrase {
            words: u32,
            separator: String,
        },
    }

    pub fn serialize<S: Serializer>(
        recipe: &Option<PasswordRecipe>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        recipe
            .as_ref()
            .map(|recipe| match recipe {
                PasswordRecipe::Characters(c) => Recipe::Characters {
                    length: c.length,
                    lowercase: c.lowercase,
                    uppercase: c.uppercase,
                    digits: c.digits,
                    symbols: c.symbols,
                    exclude_lookalikes: c.exclude_lookalikes,
                },
                PasswordRecipe::Passphrase(p) => Recipe::Passphrase {
                    words: p.words,
                    separator: p.separator.clone(),
                },
            })
            .serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<PasswordRecipe>, D::Error> {
        Ok(
            Option::<Recipe>::deserialize(deserializer)?.map(|recipe| match recipe {
                Recipe::Characters {
                    length,
                    lowercase,
                    uppercase,
                    digits,
                    symbols,
                    exclude_lookalikes,
                } => PasswordRecipe::Characters(CharacterRecipe {
                    length,
                    lowercase,
                    uppercase,
                    digits,
                    symbols,
                    exclude_lookalikes,
                    ..CharacterRecipe::default()
                }),
                Recipe::Passphrase { words, separator } => {
                    PasswordRecipe::Passphrase(PassphraseRecipe {
                        words,
                        separator,
                        ..PassphraseRecipe::default()
                    })
                }
            }),
        )
    }
}
