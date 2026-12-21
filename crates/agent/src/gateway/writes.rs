//! A Gateway's writes (ADR 0015 "Writes stay in its own subgroup", ADR 0016 "Writes are narrow
//! unless the user widens them"): `POST /logins` creates a login, with a password the Gateway
//! supplies, directly in the pairing's own subgroup, or in the Group it names, and `PATCH
//! /logins/{ref}` changes the username or password of a login, and nothing else.
//!
//! Only a pairing with the create right writes; one without is refused as *read only*. Without
//! "may write in its scope", a login it sees elsewhere, even in a subgroup it reads, is refused
//! as *not writable*, so the Gateway can tell the two apart; with it, it also creates logins in
//! any Group of its scope and changes any login it lists, except anywhere under the Agent group
//! but its own subgroup, where only the pairing whose subgroup it is writes, also refused as
//! *not writable*. A Group or an Entry it doesn't reach, Hidden from Agents, in the Recycle Bin or
//! outside its scope, is answered as one that doesn't exist. Each write is decided by the write
//! decision ([`crate::decision`]): every Group a Gateway pairing is given carries a Standing
//! approval, so a write runs unattended, except to an Entry marked Always ask, or a change
//! outside its own subgroup that would push a version out of the Entry's history: those ask the
//! user on an Approver, as a resolve of an Entry marked Always ask does, and wait as it waits,
//! withdrawn when the gateway hangs up, and refused as `not_approved` unless the user allows it
//! ([`GatewaySession::resolve_until`]). A change goes through the Workspace's ordinary edit, so
//! the version it replaces stays in the Entry's history for the user to see and restore. Nothing
//! is ever deleted. Every write, and every refused one, a body that can't be read included, is
//! audited with the Gateway's claim of whom it was for, what it named, why, and the rule that
//! decided it, never with a value or the body.

use std::time::Instant;

use keefast_core::{EntryFields, EntryId, GroupId, HistoryLoss};
use keefast_workspace::{EditVaultError, VaultId, Workspace};
use secrecy::SecretString;
use serde::Deserialize;
use zeroize::Zeroizing;

use super::items::{GatewayItem, ItemDetails, LOGIN_TAG, gateway_item, is_https};
use super::session::{Asking, Call, GatewayError, GatewaySession, Unapproved};
use crate::approver::{
    AgentPrompt, CallOff, MAX_SHOWN_REFERENCE, MAX_SHOWN_TITLE, WritePrompt, one_line,
};
use crate::audit::{AuditAction, AuditEntry, ClaimedFor, DecidingRule};
use crate::decision::{self, Verdict, Written};
use crate::names;
use crate::scope::{Lookup, PairingScope, WHOLE_VAULT, hidden_group};
use crate::store::MAX_VALUE;
use crate::{AgentPairing, PairingKind, VaultAccess};

/// Why a login's title is refused when it isn't one a pairing may write ([`names::refusal`]).
const BAD_TITLE: &str = "a login's title is one line of at most 512 characters, without \
                         characters that show as nothing or reorder the text around them";
const _: () = assert!(names::MAX_NAME == 512);

/// Why a value is refused as too long.
const TOO_LONG: &str = "each of a login's fields is at most 65536 bytes";
const _: () = assert!(MAX_VALUE == 65536);

/// Why a write whose body can't be read is refused, as the audit log records it.
const UNREADABLE_BODY: &str = "the request's body can't be read";

/// Why a write outside the pairing's own subgroup is refused when it may write only there.
const OUTSIDE: &str = "outside the pairing's own subgroup";
/// Why a write is refused anywhere in the Agent group but the pairing's own subgroup.
const OTHERS: &str = "in the Agent group, outside the pairing's own subgroup";
/// A login to create, as `POST /logins` takes it: `{ title, group?, username?, password,
/// website?, notes?, for? }`. Its `Debug` hides the password.
#[derive(Clone, Deserialize)]
pub struct NewLogin {
    #[serde(default)]
    pub title: String,
    /// The Group to create it in, by its path from the root Group as `whoami` shows paths (`/`
    /// for the root Group) or its UUID: one the pairing reaches, and other than its own subgroup
    /// only if it may write in its scope. Its own subgroup when left out.
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    password: Option<Zeroizing<String>>,
    /// An `https` URL; a login without one is tagged [`LOGIN_TAG`], so it is still listed.
    #[serde(default)]
    pub website: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    /// Whom the Gateway says the login is for: its claim, which keefast logs and can't verify.
    #[serde(default, rename = "for")]
    pub claimed_for: Option<ClaimedFor>,
}

/// A change to a login, as `PATCH /logins/{ref}` takes it: `{ username?, password?, for? }`.
/// Its `Debug` hides the password.
#[derive(Clone, Deserialize)]
pub struct LoginChange {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    password: Option<Zeroizing<String>>,
    #[serde(default, rename = "for")]
    pub claimed_for: Option<ClaimedFor>,
}

impl std::fmt::Debug for NewLogin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewLogin")
            .field("title", &self.title)
            .field("group", &self.group)
            .field("username", &self.username)
            .field("website", &self.website)
            .field("claimed_for", &self.claimed_for)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for LoginChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginChange")
            .field("username", &self.username)
            .field("claimed_for", &self.claimed_for)
            .finish_non_exhaustive()
    }
}

/// What one look at the Vault made of a write: written, or to be asked about first.
enum Step {
    Done(GatewayItem),
    Ask(Box<WriteAsking>),
}

/// A write the user is asked about, as the first look found it.
struct WriteAsking {
    asking: Asking,
    written: Written,
    /// The path the prompt showed it at, whole: the Entry's, or the new login's in its Group.
    path: String,
    /// What the prompt said it pushes out of the Entry's history.
    loss: HistoryLoss,
}

/// What the write decision, or the user's answer, says of a write.
enum Decided {
    /// Write it, logging the rule, and why when the user allowed it at a prompt.
    Write {
        by: Option<DecidingRule>,
        reason: Option<&'static str>,
    },
    Ask(Box<WriteAsking>),
}

/// A write, as the write decision and its prompt see it.
struct Target<'t> {
    written: Written,
    /// Whether it is directly in the pairing's own subgroup.
    own: bool,
    /// What it pushes out of the Entry's history.
    loss: HistoryLoss,
    /// The Entry it changes: none for a new one.
    entry: Option<(EntryId, &'t str)>,
    /// The Entry's title, or the new one's.
    title: &'t str,
    /// Its path from the root Group.
    path: String,
    /// For a new login, the path of the Group it goes in.
    new_in: Option<String>,
    /// The names of the fields it sets.
    fields: Vec<String>,
}

impl GatewaySession {
    /// Creates `request` as [`Self::create_login_until`] does, for a caller that never goes
    /// away.
    pub fn create_login(
        &self,
        vault: &impl VaultAccess,
        request: &NewLogin,
    ) -> Result<GatewayItem, GatewayError> {
        self.create_login_until(vault, request, &CallOff::new())
    }

    /// Creates `request` in the pairing's own subgroup, or in the Group it names, and answers
    /// it as the list shows it. A create that asks the user waits for the answer, as
    /// [`Self::write_until`] says.
    pub fn create_login_until(
        &self,
        vault: &impl VaultAccess,
        request: &NewLogin,
        call_off: &CallOff,
    ) -> Result<GatewayItem, GatewayError> {
        let title = request.title.trim();
        let named = match request.group.as_deref().filter(|group| !group.is_empty()) {
            Some(WHOLE_VAULT) | None => title.to_owned(),
            Some(group) => format!("{group}/{title}"),
        };
        let call = Call {
            named: Some(&named),
            ..Call::of(AuditAction::CreateLogin, request.claimed_for.as_ref())
        };
        self.write_until(
            vault,
            &call,
            call_off,
            |workspace, id, pairing, call, asked| {
                self.create_step(workspace, id, pairing, request, call, asked)
            },
        )
    }

    /// Changes `reference` as [`Self::update_login_until`] does, for a caller that never goes
    /// away.
    pub fn update_login(
        &self,
        vault: &impl VaultAccess,
        reference: &str,
        request: &LoginChange,
    ) -> Result<GatewayItem, GatewayError> {
        self.update_login_until(vault, reference, request, &CallOff::new())
    }

    /// Changes the username or password of the login `reference`, in the pairing's own
    /// subgroup or, if it may write in its scope, anywhere it lists it, keeping the version it
    /// replaces in the Entry's history, and answers it as the list shows it. A change that asks
    /// the user waits for the answer, as [`Self::write_until`] says.
    pub fn update_login_until(
        &self,
        vault: &impl VaultAccess,
        reference: &str,
        request: &LoginChange,
        call_off: &CallOff,
    ) -> Result<GatewayItem, GatewayError> {
        let call = Call {
            named: Some(reference),
            ..Call::of(AuditAction::UpdateLogin, request.claimed_for.as_ref())
        };
        self.write_until(
            vault,
            &call,
            call_off,
            |workspace, id, pairing, call, asked| {
                self.update_step(workspace, id, pairing, reference, request, call, asked)
            },
        )
    }

    /// A write, in up to three steps, as a resolve of an Entry marked Always ask goes
    /// ([`Self::resolve_until`]): decide it, holding the Workspace, and write it at once if it
    /// is allowed; otherwise ask the user, without the Workspace, for as long as a resolve
    /// waits, unless too many of the pairing's resolves and writes wait already, or until
    /// `call_off`, when the gateway goes away; then, holding it again, look at the Vault
    /// afresh, and write what the user allowed if it is still the write they were shown,
    /// never deciding it afresh. Refused at or after its prompt, it is answered `not_approved`
    /// with its reason, or as the Vault then is, and logged as an allow that came to nothing.
    fn write_until(
        &self,
        vault: &impl VaultAccess,
        call: &Call<'_>,
        call_off: &CallOff,
        step: impl Fn(
            &mut Workspace,
            VaultId,
            &AgentPairing,
            &Call<'_>,
            Option<&WriteAsking>,
        ) -> Result<Step, GatewayError>,
    ) -> Result<GatewayItem, GatewayError> {
        let asking = match self.write(vault, call, |workspace, id, pairing| {
            step(workspace, id, pairing, call, None)
        })? {
            Step::Done(item) => return Ok(item),
            Step::Ask(asking) => asking,
        };
        let asked = &asking.asking;
        if let Some(unapproved) = self.ask_user(&asked.prompt, call_off) {
            self.audit_refused_answer(asked, call, asked.now(vault), unapproved.logged_write());
            return Err(GatewayError::WriteNotApproved(unapproved));
        }
        // Allowed as the gateway went away: nobody would hear that it was written.
        if call_off.is_called_off() {
            self.audit_refused_answer(
                asked,
                call,
                asked.now(vault),
                "allowed once at a prompt, but the gateway went away before it was written",
            );
            return Err(GatewayError::WriteNotApproved(Unapproved::Withdrawn));
        }
        let answered = Call {
            answered: Some(asked),
            ..*call
        };
        let written = self.write(vault, &answered, |workspace, id, pairing| {
            step(workspace, id, pairing, &answered, Some(&asking))
        });
        let (reason, refusal) = match written {
            Ok(Step::Done(item)) => return Ok(item),
            // Answered, a write is written or refused, never asked about again.
            Ok(Step::Ask(_)) => (
                Unapproved::Changed.logged_write(),
                GatewayError::WriteNotApproved(Unapproved::Changed),
            ),
            Err(GatewayError::Locked) => (
                "allowed once at a prompt, but keefast was locked before it was written",
                GatewayError::Locked,
            ),
            Err(GatewayError::Unauthorized) => (
                "allowed once at a prompt, but the pairing was revoked before it was written",
                GatewayError::Unauthorized,
            ),
            // Logged where it was refused.
            Err(error) => return Err(error),
        };
        self.audit_refused_answer(asked, call, asked.now(vault), reason);
        Err(refusal)
    }

    fn create_step(
        &self,
        workspace: &mut Workspace,
        id: VaultId,
        pairing: &AgentPairing,
        request: &NewLogin,
        call: &Call<'_>,
        asked: Option<&WriteAsking>,
    ) -> Result<Step, GatewayError> {
        let fields = fields_of(request)
            .map_err(|reason| self.refuse_input(workspace, pairing, call, None, reason))?;
        let (group, by, reason) = {
            let scope = PairingScope::open(workspace, id, self.pairing(), PairingKind::Gateway)?;
            let (group, own, group_path) =
                self.login_group(workspace, &scope, call, request.group.as_deref())?;
            // Outside its own subgroup, which main let a title hold a / in, a / would read as a
            // Group's: `CI/x` in `Dev` has the path of an `x` in `Dev/CI`.
            if !own && names::has_slash(&fields.title) {
                return Err(self.refuse_input(
                    workspace,
                    pairing,
                    call,
                    None,
                    "a login's title outside the pairing's own subgroup can't have a / or a \
                     character that reads as one: name its Group as `group` instead",
                ));
            }
            // Outside its own subgroup, a new login's title is told apart from the others there.
            if !own && title_taken(&scope, group, &fields.title) {
                return Err(self.refuse_input(
                    workspace,
                    pairing,
                    call,
                    None,
                    "a login whose title reads the same, told apart only by case, spaces or \
                     the width of its letters, is already in that Group: choose another title",
                ));
            }
            let target = Target {
                written: Written::NewIn(group),
                own,
                loss: HistoryLoss::default(),
                entry: None,
                title: &fields.title,
                path: if group_path.is_empty() {
                    fields.title.clone()
                } else {
                    format!("{group_path}/{}", fields.title)
                },
                new_in: Some(if group_path.is_empty() {
                    WHOLE_VAULT.to_owned()
                } else {
                    group_path
                }),
                fields: created_fields(&fields),
            };
            match self.decide(workspace, &scope, call, target, asked)? {
                Decided::Write { by, reason } => (group, by, reason),
                Decided::Ask(asking) => return Ok(Step::Ask(asking)),
            }
        };
        let created = workspace.create_entry(id, group, &fields);
        let entry = self.edited(
            workspace,
            pairing,
            call,
            None,
            created,
            GatewayError::ReadOnly,
        )?;
        self.audit_written(workspace, pairing, call, (entry, &fields.title), by, reason);
        Ok(Step::Done(item_of(workspace, id, entry)))
    }

    #[allow(clippy::too_many_arguments)]
    fn update_step(
        &self,
        workspace: &mut Workspace,
        id: VaultId,
        pairing: &AgentPairing,
        reference: &str,
        request: &LoginChange,
        call: &Call<'_>,
        asked: Option<&WriteAsking>,
    ) -> Result<Step, GatewayError> {
        let (entry, fields, by, reason) = {
            let scope = PairingScope::open(workspace, id, self.pairing(), PairingKind::Gateway)?;
            let found = EntryId::from_hex(reference)
                .and_then(|id| scope.entry(id))
                .and_then(|readable| Some((readable, gateway_item(readable.entry)?)));
            let Some((readable, item)) = found else {
                self.audit(workspace, pairing, call, None, Some("not found"));
                return Err(GatewayError::NotFound);
            };
            let entry = readable.entry;
            let audited = Some((entry.id(), entry.title()));
            if !scope.may_write(readable.own, readable.others) {
                let refusal = if scope.writes_in_scope() {
                    OTHERS
                } else {
                    OUTSIDE
                };
                self.audit(workspace, pairing, call, audited, Some(refusal));
                return Err(GatewayError::NotWritable);
            }
            if !matches!(item.details, ItemDetails::Login { .. }) {
                return Err(self.refuse_input(
                    workspace,
                    pairing,
                    call,
                    audited,
                    "that item is a key: only a login's username and password change here",
                ));
            }
            let mut changed = EntryFields::from(entry);
            let mut set = Vec::new();
            if let Some(username) = &request.username {
                if username.len() > MAX_VALUE {
                    return Err(self.refuse_input(workspace, pairing, call, audited, TOO_LONG));
                }
                changed.username = username.clone();
                set.push("username".to_owned());
            }
            match password_of(request.password.as_ref()) {
                Ok(Some(password)) => {
                    changed.password = password;
                    set.push("password".to_owned());
                }
                Ok(None) => {}
                Err(reason) => {
                    return Err(self.refuse_input(workspace, pairing, call, audited, reason));
                }
            }
            // What the change drops, so any prompt shown says so; it asks for that alone only
            // outside the own subgroup ([`decide_write`](crate::decision)).
            let loss = scope
                .vault()
                .update_history_loss(entry.id(), &changed)
                .unwrap_or(HistoryLoss {
                    dropped: 0,
                    replaced_lost: true,
                });
            let target = Target {
                written: Written::Entry(entry.id()),
                own: readable.own,
                loss,
                entry: audited,
                title: entry.title(),
                path: readable.path.clone(),
                new_in: None,
                fields: set,
            };
            match self.decide(workspace, &scope, call, target, asked)? {
                Decided::Write { by, reason } => (entry.id(), changed, by, reason),
                Decided::Ask(asking) => return Ok(Step::Ask(asking)),
            }
        };
        let updated = workspace.update_entry(id, entry, &fields);
        let audited = Some((entry, fields.title.as_str()));
        self.edited(
            workspace,
            pairing,
            call,
            audited,
            updated,
            GatewayError::NotWritable,
        )?;
        self.audit_written(workspace, pairing, call, (entry, &fields.title), by, reason);
        Ok(Step::Done(item_of(workspace, id, entry)))
    }

    /// The Group a login is created in, whether it is the pairing's own subgroup, and its path:
    /// that one unless `name` names another, by its path or UUID, among the Groups the pairing
    /// reaches. One it doesn't reach is answered as one that doesn't exist.
    fn login_group(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        call: &Call<'_>,
        name: Option<&str>,
    ) -> Result<(GroupId, bool, String), GatewayError> {
        let pairing = scope.pairing();
        let Some(name) = name.filter(|name| !name.is_empty()) else {
            // Only a pairing that writes in its scope gets here without its own subgroup.
            let Some(own) = scope.own_path() else {
                let refusal = Some(match pairing.needs_new_subgroup() {
                    Some(_) => crate::session::NEEDS_NEW_SUBGROUP,
                    None => "the pairing's own subgroup is gone or Hidden from Agents",
                });
                self.audit(workspace, pairing, call, None, refusal);
                return Err(GatewayError::ReadOnly);
            };
            return Ok((pairing.group(), true, own.trim_end_matches('/').to_owned()));
        };
        match scope.group(name) {
            Ok(group) if scope.may_write(group.own, group.others) => {
                Ok((group.id, group.own, group.path.clone()))
            }
            Ok(_) => {
                let refusal = if scope.writes_in_scope() {
                    OTHERS
                } else {
                    OUTSIDE
                };
                self.audit(workspace, pairing, call, None, Some(refusal));
                Err(GatewayError::NotWritable)
            }
            Err(Lookup::Unknown) => {
                self.audit(workspace, pairing, call, None, Some("no such Group"));
                Err(GatewayError::NoSuchGroup)
            }
            Err(Lookup::Ambiguous) => Err(self.refuse_input(
                workspace,
                pairing,
                call,
                None,
                "more than one Group is at that path: name it by its UUID",
            )),
        }
    }

    /// What the write decision says of `target`: write it, with the rule to log, or ask, or its
    /// refusal, audited. Once the user was asked (`asked`), it is written if it is still what
    /// they were shown, never decided afresh.
    fn decide(
        &self,
        workspace: &Workspace,
        scope: &PairingScope<'_>,
        call: &Call<'_>,
        target: Target<'_>,
        asked: Option<&WriteAsking>,
    ) -> Result<Decided, GatewayError> {
        let pairing = scope.pairing();
        if let Some(asked) = asked {
            // A gateway's create never asks, every Group it reaches standing as its approval, and
            // it changes a login named by UUID only, so today the target is always the one asked
            // about; this keeps it so, should either change.
            let changed = if asked.written != target.written {
                "the Group had left the pairing's reach, or another had taken its place"
            } else if target.path != asked.path {
                "the Entry's title or its Group's path was no longer what the prompt showed"
            } else if target.loss.exceeds(&asked.loss) {
                "it would by then push more out of the Entry's history than the prompt said"
            } else {
                return Ok(Decided::Write {
                    by: Some(asked.asking.by),
                    reason: Some("allowed once at a prompt"),
                });
            };
            self.audit(workspace, pairing, call, target.entry, Some(changed));
            return Err(GatewayError::WriteNotApproved(Unapproved::Changed));
        }
        let decision = decision::decide_write(
            scope,
            target.written,
            target.own,
            target.loss.drops(),
            workspace.now(),
        );
        match decision.verdict {
            Verdict::Allow => Ok(Decided::Write {
                by: decision.by,
                reason: None,
            }),
            Verdict::Deny => {
                let refusal = Some("denied");
                self.audit_decided(workspace, pairing, call, target.entry, refusal, decision.by);
                Err(GatewayError::NotWritable)
            }
            Verdict::Ask { .. } => {
                let by = decision.by.unwrap_or(DecidingRule::Prompt);
                Ok(Decided::Ask(Box::new(WriteAsking {
                    asking: Asking {
                        prompt: write_prompt(pairing, call, &target, by),
                        entry: match target.entry {
                            Some((id, title)) => AuditEntry {
                                uuid: id.to_hex(),
                                title: title.to_owned(),
                            },
                            None => AuditEntry::named(&target.path).unwrap_or(AuditEntry {
                                uuid: String::new(),
                                title: String::new(),
                            }),
                        },
                        by,
                        time: workspace.now().unix_seconds(),
                        since: Instant::now(),
                    },
                    written: target.written,
                    path: target.path,
                    loss: target.loss,
                })))
            }
        }
    }

    /// Audits a write just made, with the rule that allowed it, and why when the user allowed
    /// it at a prompt.
    fn audit_written(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        call: &Call<'_>,
        entry: (EntryId, &str),
        by: Option<DecidingRule>,
        reason: Option<&str>,
    ) {
        let mut record = self.record(workspace, pairing, call, Some(entry), None);
        record.decided_by = by;
        record.reason = reason.map(str::to_owned);
        self.log(record);
    }

    /// What the Workspace's write came to: what it made, or its refusal, audited, as `otherwise`,
    /// unless the Vault closed, answered `Locked`, which [`Self::write_until`] logs.
    fn edited<T>(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        call: &Call<'_>,
        entry: Option<(EntryId, &str)>,
        edited: Result<T, EditVaultError>,
        otherwise: GatewayError,
    ) -> Result<T, GatewayError> {
        match edited {
            Ok(edited) => Ok(edited),
            Err(EditVaultError::VaultNotOpen) => Err(GatewayError::Locked),
            Err(error) => {
                let refusal = format!("keefast couldn't write it: {error}");
                self.audit(workspace, pairing, call, entry, Some(&refusal));
                Err(otherwise)
            }
        }
    }

    /// Audits a write of `action` whose body can't be read as denied, with the Gateway's claim
    /// of whom it was for when the body is JSON with a `for` that reads as one, and never
    /// anything else of the body. The Gateway is answered `invalid_input` either way, so a
    /// locked Vault or a pairing gone since its token was checked goes unaudited.
    pub fn refuse_unreadable_write(
        &self,
        vault: &impl VaultAccess,
        action: AuditAction,
        body: &[u8],
    ) {
        let claimed_for = serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|mut body| body.get_mut("for").map(serde_json::Value::take))
            .and_then(|claim| serde_json::from_value::<ClaimedFor>(claim).ok());
        let call = Call::of(action, claimed_for.as_ref());
        vault.read(|workspace, id| {
            if let Ok(scope) =
                PairingScope::open(workspace, id, self.pairing(), PairingKind::Gateway)
            {
                self.audit(
                    workspace,
                    scope.pairing(),
                    &call,
                    None,
                    Some(UNREADABLE_BODY),
                );
            }
        });
    }

    /// Runs `f` to change the Vault with the pairing, read afresh: `Locked` while the Vault is,
    /// `Unauthorized` once the pairing is gone, and `ReadOnly`, audited, without the create
    /// right, or without its own subgroup unless it may write in its scope.
    fn write<T>(
        &self,
        vault: &impl VaultAccess,
        call: &Call<'_>,
        f: impl FnOnce(&mut Workspace, VaultId, &AgentPairing) -> Result<T, GatewayError>,
    ) -> Result<T, GatewayError> {
        vault
            .edit(|workspace, id| {
                let pairing = {
                    let scope =
                        PairingScope::open(workspace, id, self.pairing(), PairingKind::Gateway)?;
                    let pairing = scope.pairing();
                    // Without its own subgroup, a pairing that writes only there writes nowhere;
                    // one that writes in its scope may still write elsewhere in it.
                    let own_gone = scope.own_path().is_none() && !scope.writes_in_scope();
                    let refusal = if !pairing.can_create() {
                        Some("the pairing may not write")
                    } else if own_gone && pairing.needs_new_subgroup().is_some() {
                        Some(crate::session::NEEDS_NEW_SUBGROUP)
                    } else if own_gone
                        && hidden_group(scope.vault(), scope.settings(), pairing.group())
                    {
                        Some("the pairing's own subgroup is Hidden from Agents")
                    } else if own_gone {
                        Some("the pairing's own subgroup is gone")
                    } else {
                        None
                    };
                    if let Some(refusal) = refusal {
                        self.audit(workspace, pairing, call, None, Some(refusal));
                        return Err(GatewayError::ReadOnly);
                    }
                    pairing.clone()
                };
                f(workspace, id, &pairing)
            })
            .unwrap_or(Err(GatewayError::Locked))
    }

    /// Audits `call` as refused for `reason`, which says what the route takes and never what
    /// was sent, and answers it as `invalid_input`.
    fn refuse_input(
        &self,
        workspace: &Workspace,
        pairing: &AgentPairing,
        call: &Call<'_>,
        entry: Option<(EntryId, &str)>,
        reason: &'static str,
    ) -> GatewayError {
        self.audit(workspace, pairing, call, entry, Some(reason));
        GatewayError::InvalidInput(reason)
    }
}

/// The Entry `request` creates, or why it is refused.
fn fields_of(request: &NewLogin) -> Result<EntryFields, &'static str> {
    let title = request.title.trim();
    if title.is_empty() {
        return Err("a login needs a title");
    }
    if names::refusal(title).is_some() {
        return Err(BAD_TITLE);
    }
    let password = password_of(request.password.as_ref())?.ok_or("a login needs a password")?;
    let website = request
        .website
        .as_deref()
        .map(str::trim)
        .filter(|website| !website.is_empty());
    if website.is_some_and(|website| !is_https(website)) {
        return Err("a login's website must be an https:// URL");
    }
    let values = [&request.username, &request.website, &request.notes];
    if values
        .into_iter()
        .flatten()
        .any(|value| value.len() > MAX_VALUE)
    {
        return Err(TOO_LONG);
    }
    Ok(EntryFields {
        title: title.to_owned(),
        username: request.username.clone().unwrap_or_default(),
        password,
        url: website.unwrap_or_default().to_owned(),
        notes: request.notes.clone().unwrap_or_default(),
        tags: match website {
            Some(_) => Vec::new(),
            None => vec![LOGIN_TAG.to_owned()],
        },
        ..EntryFields::default()
    })
}

/// The names of the fields a new login sets, for its prompt.
fn created_fields(fields: &EntryFields) -> Vec<String> {
    let set = [
        ("title", true),
        ("username", !fields.username.is_empty()),
        ("password", true),
        ("website", !fields.url.is_empty()),
        ("notes", !fields.notes.is_empty()),
    ];
    set.into_iter()
        .filter(|(_, set)| *set)
        .map(|(name, _)| name.to_owned())
        .collect()
}

/// Whether an Entry the pairing reads in `group` has `title`, or one that reads like it.
fn title_taken(scope: &PairingScope<'_>, group: GroupId, title: &str) -> bool {
    scope
        .vault()
        .group(group)
        .into_iter()
        .flat_map(|group| group.entries())
        .any(|entry| scope.entry(entry.id()).is_some() && names::read_alike(entry.title(), title))
}

/// The prompt for `target`, a write `call` asks about under `by`: it names the Entry changed,
/// or the Group and title of the login created, the fields' names, never a value, whether it
/// pushes a version out of the Entry's history, and whom the gateway says it is for, and can't
/// be remembered.
fn write_prompt(
    pairing: &AgentPairing,
    call: &Call<'_>,
    target: &Target<'_>,
    by: DecidingRule,
) -> AgentPrompt {
    let action = call.action.as_str().to_owned();
    let reference = one_line(&target.path, MAX_SHOWN_REFERENCE);
    AgentPrompt {
        pairing: pairing.name().to_owned(),
        entry_uuid: target.entry.map(|(id, _)| id.to_hex()).unwrap_or_default(),
        entry_title: one_line(target.title, MAX_SHOWN_TITLE),
        reference: reference.clone(),
        program: action.clone(),
        command: vec![action, reference],
        can_remember: false,
        host: None,
        reveal: false,
        always_ask: by == DecidingRule::AlwaysAsk,
        write: Some(WritePrompt {
            action: call.action,
            fields: target.fields.clone(),
            new_in: target
                .new_in
                .as_deref()
                .map(|at| one_line(at, MAX_SHOWN_REFERENCE)),
            drops_history: target.loss.into(),
        }),
        resolve: false,
        claimed_for: call.claimed_for.and_then(ClaimedFor::capped),
    }
}

/// The password a write sets: `None` when it sets none, and refused when it is empty.
fn password_of(password: Option<&Zeroizing<String>>) -> Result<Option<SecretString>, &'static str> {
    match password {
        None => Ok(None),
        Some(password) if password.is_empty() => {
            Err("a login needs a password, and it can't be empty")
        }
        Some(password) if password.len() > MAX_VALUE => Err(TOO_LONG),
        Some(password) => Ok(Some(SecretString::from(password.as_str().to_owned()))),
    }
}

/// The login `entry`, just written, as the list shows it.
fn item_of(workspace: &Workspace, id: VaultId, entry: EntryId) -> GatewayItem {
    workspace
        .readable_vault(id)
        .and_then(|open| open.vault().entry(entry))
        .and_then(gateway_item)
        .expect("a login just written has an https website or the login tag, and a password")
}
