//! Agents creating secrets (ADR 0012 "Agents create secrets", ADR 0016 "Writes are narrow
//! unless the user widens them"): `create_entry`, whose password keefast can generate and never
//! returns, and `store`, which sets one field from a value the Agent piped to `keefast-agent
//! store`, so a secret it mints never passes through its context.
//!
//! Only an Agent pairing with the create right writes. It writes Entries directly in its own
//! subgroup, unasked, as it always did; with "may write in its scope" too, it also creates
//! Entries in any Group of its Pairing scope and changes fields of any Entry it reads, never one
//! Hidden from Agents, in the Recycle Bin or outside its scope, which it is told of as of one
//! that doesn't exist. Each write is decided by the write decision ([`crate::decision`]):
//! Always ask asks, wherever the Entry is; a Standing approval lets a write outside the own
//! subgroup run unattended; otherwise the Default agent policy asks or denies. A write that
//! asks lets go of the Workspace while the Approver is asked, then looks at the Vault afresh,
//! so a switch turned off, a lock or a revoke meanwhile writes nothing.
//!
//! Agents never delete, move or rename. A changed Entry goes through the Workspace's ordinary
//! edit, so its previous version stays in its history for the user to see and restore, and only
//! the field asked for changes; nothing is written to an Entry's custom data, whose writes skip
//! history. Every write, and every refused one, is audited with the Entry and the field's name,
//! and the rule that decided it, never its value.

use std::collections::BTreeMap;

use keefast_core::{CustomField, EntryFields, EntryId, GroupId, PasswordRecipe};
use keefast_workspace::{VaultId, Workspace};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{AgentError, AgentReply, AgentSession, SecretReference, VaultAccess};
use crate::approver::{AgentPrompt, Approval, WritePrompt};
use crate::audit::{AuditAction, AuditEntry, AuditOutcome, AuditRecord, DecidingRule};
use crate::decision::{self, Verdict, Written};
use crate::scope::{Lookup, PairingScope, WHOLE_VAULT, group_path, hidden_group};
use crate::{AgentPairing, PairingKind};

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
    /// Custom fields by name. They aren't secret, and are stored unprotected: a secret goes in
    /// with a generated password or `keefast-agent store`, never through the Agent's context.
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
    /// The field `name` means. Notes and the title aren't fields a Secret reference reaches, so
    /// they can't be set either; KeePass's own names for the standard fields would shadow them.
    fn named(name: &str) -> Result<Self, AgentError> {
        let bad = |message: String| Err(AgentError::BadEntry(message));
        let lower = name.to_lowercase();
        match lower.as_str() {
            "notes" => bad("Agents can't set an Entry's notes".to_owned()),
            "title" => bad(
                "the title is the last step of the Entry's path, before #: store sets a field"
                    .to_owned(),
            ),
            "password" | "username" | "url" if name != lower => {
                bad(format!("write the field as #{lower}"))
            }
            "password" => Ok(Self::Password),
            "username" => Ok(Self::Username),
            "url" => Ok(Self::Url),
            _ if name.trim() != name => bad(format!(
                "the field name \"{name}\" starts or ends with spaces, which KeePass clients trim"
            )),
            _ => Ok(Self::Custom(name.to_owned())),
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
}

/// The path of a new Entry titled `title` in the Group at `group_path`.
fn path_in(group_path: &str, title: &str) -> String {
    if group_path.is_empty() {
        title.to_owned()
    } else {
        format!("{group_path}/{title}")
    }
}

/// What an Agent's write is audited as: its action, and for a `store`, the field.
struct Write<'a> {
    action: AuditAction,
    field: Option<&'a str>,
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
    /// The rule the answer is logged under.
    by: DecidingRule,
    /// The Workspace's time then, for the log if the Vault locks meanwhile.
    time: i64,
}

/// What the write decision, with the user's answer if they were asked, says of a write.
enum Decided {
    /// Write it, logging `by`, and why when the user allowed it at a prompt.
    Write {
        by: Option<DecidingRule>,
        reason: Option<&'static str>,
    },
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
        let write = Write {
            action: AuditAction::Create,
            field: None,
        };
        self.write_in_steps(vault, &write, |workspace, id, answered| {
            self.create_in(workspace, id, &request, answered)
        })
    }

    pub(super) fn store(
        &self,
        vault: &impl VaultAccess,
        request: StoreSecret,
    ) -> Result<AgentReply, AgentError> {
        let field = request
            .reference
            .rsplit_once('#')
            .map_or("", |(_, field)| field);
        let write = Write {
            action: AuditAction::Store,
            field: Some(field),
        };
        self.write_in_steps(vault, &write, |workspace, id, answered| {
            self.store_in(workspace, id, &request, answered)
        })
    }

    /// A write, in up to three steps, as a use goes: decide it, holding the Workspace, and write
    /// it at once if it is allowed; otherwise ask the Approver, without the Workspace; then,
    /// holding it again, look at the Vault afresh, since the pairing, its switch, the Entry or
    /// the time may have changed meanwhile, and write what the user allowed, if it is still the
    /// same write. A Vault locked or a pairing revoked meanwhile writes nothing, and the log says
    /// the user's allow came to nothing.
    fn write_in_steps(
        &self,
        vault: &impl VaultAccess,
        write: &Write<'_>,
        step: impl Fn(&mut Workspace, VaultId, Option<&WriteAsking>) -> Result<Step, AgentError>,
    ) -> Result<AgentReply, AgentError> {
        let asking = match vault
            .edit(|workspace, id| step(workspace, id, None))
            .unwrap_or(Err(AgentError::Locked))?
        {
            Step::Done(reply) => return Ok(reply),
            Step::Ask(asking) => asking,
        };
        self.ask_write(vault, &asking, write)?;
        match vault.edit(|workspace, id| step(workspace, id, Some(&asking))) {
            Some(Ok(Step::Done(reply))) => Ok(reply),
            // Answered, it is written or refused: never asked again.
            Some(Ok(Step::Ask(_))) => Err(AgentError::ChangedWhileAsked(
                asking.prompt.reference.clone(),
            )),
            Some(Err(AgentError::NotPaired)) => {
                self.audit_answer(
                    &asking,
                    write,
                    asking.time,
                    "allowed once at a prompt, but the pairing was revoked before it was written",
                );
                Err(AgentError::NotPaired)
            }
            Some(Err(error)) => Err(error),
            None => {
                self.audit_answer(
                    &asking,
                    write,
                    asking.time,
                    "allowed once at a prompt, but keefast was locked before it was written",
                );
                Err(AgentError::Locked)
            }
        }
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
        let (reason, refusal) = match self.approver.ask(&asking.prompt) {
            // Offered no remembering, so a wish to is ignored.
            Approval::Allow { .. } => return Ok(()),
            Approval::Deny { .. } => (
                "denied once at a prompt",
                AgentError::WriteDenied(reference),
            ),
            Approval::Unanswered => (
                "nobody answered the prompt in time",
                AgentError::WriteUnanswered(reference),
            ),
            Approval::NoApprover => (
                "no Approver to ask",
                AgentError::WriteNeedsApprover {
                    reference,
                    always_ask: asking.by == DecidingRule::AlwaysAsk,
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
        let prompt = &asking.prompt;
        self.audit.record(AuditRecord {
            time,
            pairing: prompt.pairing.clone(),
            pairing_id: self.pairing().as_str().to_owned(),
            kind: PairingKind::Agent,
            action: write.action,
            entry: (!prompt.entry_uuid.is_empty()).then(|| AuditEntry {
                uuid: prompt.entry_uuid.clone(),
                title: prompt.entry_title.clone(),
            }),
            program: None,
            method: None,
            host: None,
            field: write.field.map(str::to_owned),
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
        answered: Option<&WriteAsking>,
    ) -> Result<Step, AgentError> {
        let write = Write {
            action: AuditAction::Create,
            field: None,
        };
        let title = request.title.trim();
        let (pairing, target, password, allowed) = {
            let scope = PairingScope::open(workspace, id, self.pairing(), PairingKind::Agent)?;
            self.writer(workspace, &scope, &write)?;
            if title.is_empty() {
                return Err(AgentError::BadEntry("the Entry needs a title".to_owned()));
            }
            if title.contains('/') {
                return Err(AgentError::BadEntry(
                    "a title can't have / in it: / separates the steps of a Secret reference's \
                     path. Name the Group the Entry goes in with group"
                        .to_owned(),
                ));
            }
            for name in request.fields.keys() {
                check_custom_field(name)?;
            }
            let target = self.create_target(workspace, &scope, request, title, &write)?;
            if scope
                .entries()
                .iter()
                .any(|known| known.path == target.path())
            {
                return Err(AgentError::EntryExists(target.path().to_owned()));
            }
            // Generated before anything is asked, so a recipe that can't make one fails first.
            let password = match &request.password {
                Some(recipe) => recipe
                    .generate()
                    .map_err(|error| AgentError::BadEntry(error.to_string()))?,
                None => SecretString::from(String::new()),
            };
            let fields = created_fields(request);
            let allowed =
                match self.decide_write(workspace, &scope, &write, &target, answered, fields)? {
                    Decided::Ask(asking) => return Ok(Step::Ask(asking)),
                    Decided::Write { by, reason } => Allowed { by, reason },
                };
            (scope.pairing().clone(), target, password, allowed)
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
        let entry = workspace
            .create_entry(id, group, &fields)
            .map_err(|error| AgentError::BadEntry(error.to_string()))?;
        self.audit_allowed(
            workspace,
            &pairing,
            &write,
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
        let Some(name) = request.group.as_deref().filter(|name| !name.is_empty()) else {
            // Its own subgroup has left the Agent group: name where the Entry would have gone,
            // unless it is Hidden from Agents, whose path no pairing is told.
            let own = scope.own_path().ok_or_else(|| {
                let at = group_path(scope.vault(), pairing.group())
                    .filter(|path| !path.is_empty())
                    .filter(|_| !hidden_group(scope.vault(), scope.settings(), pairing.group()))
                    .unwrap_or_else(|| pairing.name().to_owned());
                AgentError::NotOwnEntry(format!("{at}/{title}"))
            })?;
            return Ok(Target::New {
                group: pairing.group(),
                group_path: own.trim_end_matches('/').to_owned(),
                title: title.to_owned(),
                path: format!("{own}{title}"),
                own: true,
            });
        };
        let outside = |at: &str| {
            let path = format!("{at}/{title}");
            self.audit_write(
                workspace,
                pairing,
                write,
                None,
                Some("outside the pairing's own subgroup"),
            );
            AgentError::NotOwnEntry(path)
        };
        match scope.group(name) {
            Ok(group) if scope.may_write(group.own) => Ok(Target::New {
                group: group.id,
                group_path: group.path.clone(),
                title: title.to_owned(),
                path: path_in(&group.path, title),
                own: group.own,
            }),
            Ok(_) => Err(outside(name)),
            // A pairing that writes only in its own subgroup is told the same of a Group it
            // can't reach as of one it reaches, so it learns nothing of what its scope leaves
            // out.
            Err(_) if !scope.writes_in_scope() => Err(outside(name)),
            Err(Lookup::Unknown) => {
                self.audit_write(workspace, pairing, write, None, Some("no such Group"));
                Err(AgentError::UnknownGroup(name.to_owned()))
            }
            Err(Lookup::Ambiguous) => Err(AgentError::AmbiguousGroup(name.to_owned())),
        }
    }

    fn store_in(
        &self,
        workspace: &mut Workspace,
        id: VaultId,
        request: &StoreSecret,
        answered: Option<&WriteAsking>,
    ) -> Result<Step, AgentError> {
        let reference = request.reference.as_str();
        let (name, field_name) = reference
            .rsplit_once('#')
            .filter(|(_, field)| !field.is_empty())
            .ok_or_else(|| AgentError::NoField(reference.to_owned()))?;
        let write = Write {
            action: AuditAction::Store,
            field: Some(field_name),
        };
        let (pairing, target, allowed) = {
            let scope = PairingScope::open(workspace, id, self.pairing(), PairingKind::Agent)?;
            self.writer(workspace, &scope, &write)?;
            let target = self.target(workspace, &scope, reference, name, &write)?;
            Field::named(field_name)?;
            if request.value().is_empty() {
                return Err(AgentError::BadEntry(
                    "there is nothing to store: the value is empty".to_owned(),
                ));
            }
            let fields = vec![field_name.to_owned()];
            let allowed =
                match self.decide_write(workspace, &scope, &write, &target, answered, fields)? {
                    Decided::Ask(asking) => return Ok(Step::Ask(asking)),
                    Decided::Write { by, reason } => Allowed { by, reason },
                };
            (scope.pairing().clone(), target, allowed)
        };
        let field = Field::named(field_name)?;
        let (entry, title, path, created) = match target {
            Target::Existing {
                id: entry,
                path,
                mut fields,
                ..
            } => {
                field.set(&mut fields, request.value());
                workspace
                    .update_entry(id, entry, &fields)
                    .map_err(|error| AgentError::BadEntry(error.to_string()))?;
                (entry, fields.title, path, false)
            }
            Target::New {
                group, title, path, ..
            } => {
                let mut fields = EntryFields {
                    title,
                    ..EntryFields::default()
                };
                field.set(&mut fields, request.value());
                let entry = workspace
                    .create_entry(id, group, &fields)
                    .map_err(|error| AgentError::BadEntry(error.to_string()))?;
                (entry, fields.title, path, true)
            }
        };
        self.audit_allowed(workspace, &pairing, &write, Some((entry, &title)), allowed);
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
        let refused = |entry: Option<(EntryId, &str)>| {
            self.audit_write(
                workspace,
                pairing,
                write,
                entry,
                Some("outside the pairing's own subgroup"),
            );
            AgentError::NotOwnEntry(reference.to_owned())
        };
        match scope.find(name) {
            Ok(found) if scope.may_write(found.own) => Ok(Target::Existing {
                id: found.entry.id(),
                path: found.path.clone(),
                fields: EntryFields::from(found.entry),
                own: found.own,
            }),
            Ok(found) => Err(refused(Some((found.entry.id(), found.entry.title())))),
            Err(Lookup::Ambiguous) => Err(AgentError::AmbiguousReference(reference.to_owned())),
            Err(Lookup::Unknown) if EntryId::from_hex(name).is_some() => {
                Err(AgentError::UnknownReference(reference.to_owned()))
            }
            Err(Lookup::Unknown) => {
                if let Some(title) = scope.new_title(name) {
                    let own = scope.own_path().unwrap_or_default();
                    return Ok(Target::New {
                        group: pairing.group(),
                        group_path: own.trim_end_matches('/').to_owned(),
                        title: title.to_owned(),
                        path: name.to_owned(),
                        own: true,
                    });
                }
                if !scope.writes_in_scope() {
                    return Err(refused(None));
                }
                // Never creates a Group: only one the pairing reaches already takes the Entry.
                let (at, title) = name.rsplit_once('/').unwrap_or(("", name));
                match scope.group_at(at) {
                    Ok(group) if !title.trim().is_empty() => Ok(Target::New {
                        group: group.id,
                        group_path: group.path.clone(),
                        title: title.to_owned(),
                        path: name.to_owned(),
                        own: group.own,
                    }),
                    Ok(_) => Err(AgentError::BadEntry("the Entry needs a title".to_owned())),
                    Err(Lookup::Ambiguous) => {
                        Err(AgentError::AmbiguousReference(reference.to_owned()))
                    }
                    Err(Lookup::Unknown) => Err(AgentError::UnknownReference(reference.to_owned())),
                }
            }
        }
    }

    /// Decides a write of `target` that sets `fields`, by the write decision, unless the user
    /// already allowed this very write at a prompt (`answered`). A deny is logged and refuses
    /// it; an ask returns the prompt, or, once the user was asked about another write, refuses
    /// it as changed meanwhile.
    fn decide_write(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        write: &Write<'_>,
        target: &Target,
        answered: Option<&WriteAsking>,
        fields: Vec<String>,
    ) -> Result<Decided, AgentError> {
        let written = target.written();
        if let Some(asked) = answered
            && asked.written == written
        {
            return Ok(Decided::Write {
                by: Some(asked.by),
                reason: Some("allowed once at a prompt"),
            });
        }
        let decision = decision::decide_write(scope, written, target.own(), workspace.now());
        let pairing = scope.pairing();
        match decision.verdict {
            Verdict::Allow => Ok(Decided::Write {
                by: decision.by,
                reason: None,
            }),
            Verdict::Deny => {
                self.audit_refused(workspace, pairing, write, target, "denied", decision.by);
                Err(AgentError::WriteDenied(target.path().to_owned()))
            }
            Verdict::Ask { .. } if answered.is_some() => {
                self.audit_refused(
                    workspace,
                    pairing,
                    write,
                    target,
                    "the Vault changed while the user was asked",
                    decision.by,
                );
                Err(AgentError::ChangedWhileAsked(target.path().to_owned()))
            }
            Verdict::Ask { .. } => {
                let by = decision.by.unwrap_or(DecidingRule::Prompt);
                Ok(Decided::Ask(Box::new(WriteAsking {
                    prompt: write_prompt(pairing, write, target, fields, by),
                    written,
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
        if !scope.pairing().can_create() {
            self.audit_write(
                workspace,
                scope.pairing(),
                write,
                None,
                Some("the pairing may not create Entries"),
            );
            return Err(AgentError::NoCreateRight);
        }
        Ok(())
    }

    /// Audits a write to `entry` refused before any rule decided it.
    fn audit_write(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        entry: Option<(EntryId, &str)>,
        refusal: Option<&str>,
    ) {
        self.audit
            .record(self.write_record(workspace, pairing, write, entry, refusal));
    }

    /// Audits a write to `target` that `by` refused, for `reason`.
    fn audit_refused(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        target: &Target,
        reason: &str,
        by: Option<DecidingRule>,
    ) {
        let mut record =
            self.write_record(workspace, pairing, write, target.audited(), Some(reason));
        record.decided_by = by;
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
        let mut record = self.write_record(workspace, pairing, write, entry, None);
        record.decided_by = allowed.by;
        record.reason = allowed.reason.map(str::to_owned);
        self.audit.record(record);
    }

    /// The record of a write to `entry`: allowed without a `refusal`, denied with one.
    fn write_record(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        write: &Write<'_>,
        entry: Option<(EntryId, &str)>,
        refusal: Option<&str>,
    ) -> AuditRecord {
        let outcome = if refusal.is_some() {
            AuditOutcome::Denied
        } else {
            AuditOutcome::Allowed
        };
        let mut record = self.record(workspace, pairing, write.action, outcome);
        record.entry = entry.map(|(id, title)| AuditEntry {
            uuid: id.to_hex(),
            title: title.to_owned(),
        });
        record.field = write.field.map(str::to_owned);
        record.reason = refusal.map(str::to_owned);
        record
    }
}

/// The prompt for a write of `target` that sets `fields`, asked under `by`: it names the Entry
/// changed, or the Group and title of the one created, and the fields' names, never a value,
/// and can't be remembered.
fn write_prompt(
    pairing: &AgentPairing,
    write: &Write<'_>,
    target: &Target,
    fields: Vec<String>,
    by: DecidingRule,
) -> AgentPrompt {
    let (entry_uuid, entry_title, new_in) = match target {
        Target::Existing { id, fields, .. } => (id.to_hex(), fields.title.clone(), None),
        Target::New {
            group_path, title, ..
        } => {
            let at = if group_path.is_empty() {
                WHOLE_VAULT.to_owned()
            } else {
                group_path.clone()
            };
            (String::new(), title.clone(), Some(at))
        }
    };
    let action = write.action.as_str().to_owned();
    AgentPrompt {
        pairing: pairing.name().to_owned(),
        entry_uuid,
        entry_title,
        reference: target.path().to_owned(),
        program: action.clone(),
        command: vec![action, target.path().to_owned()],
        can_remember: false,
        host: None,
        reveal: false,
        always_ask: by == DecidingRule::AlwaysAsk,
        write: Some(WritePrompt {
            action: write.action,
            fields,
            new_in,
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

/// A custom field `create_entry` may set: one a Secret reference can reach, by a name that
/// isn't a standard field's.
fn check_custom_field(name: &str) -> Result<(), AgentError> {
    match Field::named(name) {
        Ok(Field::Custom(_)) if !name.is_empty() => Ok(()),
        Ok(_) => Err(AgentError::BadEntry(format!(
            "{name} is one of the Entry's own fields, not a custom field: set it by its own name"
        ))),
        Err(error) => Err(error),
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
