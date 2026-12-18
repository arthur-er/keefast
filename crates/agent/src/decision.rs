//! The one decision that allows, denies or asks about a pairing's use of an Entry (ADR 0012
//! "Agent access decisions", ADR 0015 "No prompt", ADR 0016 "One order decides").
//!
//! [`AgentSession`](crate::AgentSession) decides each Entry a `run` or an `http_request` uses
//! here, and [`GatewaySession`](crate::gateway::GatewaySession) each resolve, so that one order
//! of rules answers for both kinds of pairing, and the audit log can say which rule it was. The
//! rules are tried in turn, and the first that answers decides:
//!
//! 1. Always ask, a mark on the Entry: the user is asked, every time, and their answer is never
//!    remembered. It wins over everything after it, the Default agent policy included, and
//!    applies to a shell or an interpreter, and to a gateway's resolve, as to any other use.
//! 2. An Agent access decision remembered for the Entry, the pairing and the program or host.
//!    Shells and interpreters are never remembered, and a gateway's resolve names no program.
//!    One may still have been remembered by a keefast that didn't yet know its program as a
//!    shell or interpreter: its deny still holds, and its allow is ignored.
//! 3. A Gateway pairing's Groups, which are its approval to resolve their Entries.
//! 4. A Standing approval on the nearest Group, at or above the Entry, that carries one for the
//!    pairing, in force by the Workspace's clock ([`crate::standing`]).
//! 5. The Default agent policy, which never allows: it asks, or denies. A Vault an older keefast
//!    set to always allow reads as ask until it is migrated to Standing approvals
//!    ([`crate::always_allow`]).
//!
//! This is ADR 0016's order whole: Always ask, a remembered Agent access decision, a Standing
//! approval, the Default agent policy, with a gateway's Groups standing in for the Standing
//! approvals ADR 0016 gives them. Since Always ask answers first, a remembered deny, a Standing
//! approval with or without its shells box (one migrated from always allow too), and a Default
//! agent policy of deny all leave a marked Entry asked about, and the audit log names Always ask
//! as the rule.
//!
//! `reveal_secret` keeps its own rule, in the session, since nothing allows a reveal ahead of
//! time.
//!
//! A write (`store`, `create_entry`, a gateway's create or change login) is decided by
//! [`decide_write`], once [`PairingScope::may_write`] lets the pairing write there at all. A
//! write names no program or host, so no Agent access decision is remembered for it, as none is
//! for a gateway's resolve (the coordinator's decision of 2026-12-18 on #223, Q1). Its order:
//!
//! 1. Always ask, for a change to an Entry so marked, wherever it is, the pairing's own subgroup
//!    included (#213 story 39).
//! 2. The pairing's own subgroup: a write directly in it is allowed by the create right alone, as
//!    it always was, unasked and with no rule logged (Q2 of the same decision; the spec's "a
//!    write is decided by the same function as a use" would drop this rule).
//! 3. A Standing approval on the nearest Group at or above the Entry changed, or the Group an
//!    Entry is created in ([`standing::decide_write`]).
//! 4. The Default agent policy: ask, or deny.
//!
//! A write's prompt never offers to remember the answer, since there is nothing to remember it
//! for.

use keefast_core::{EntryId, GroupId, Timestamp};

use crate::audit::DecidingRule;
use crate::programs::is_shell_or_interpreter;
use crate::scope::PairingScope;
use crate::standing;
use crate::{AgentDecision, AgentUse, DefaultAgentPolicy};

/// A use of an Entry, as the decision sees it.
pub(crate) enum Use<'a> {
    /// An Agent pairing's use with a program (`run`) or at a host (`http_request`).
    Agent(&'a AgentUse),
    /// A Gateway pairing's resolve, which names no program.
    Resolve,
}

impl Use<'_> {
    pub(crate) fn is_shell_or_interpreter(&self) -> bool {
        matches!(self, Self::Agent(AgentUse::Program(program)) if is_shell_or_interpreter(program))
    }
}

/// What the decision answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Allow,
    Deny,
    /// The user decides, at a prompt; `can_remember` says whether it offers to remember their
    /// answer as an Agent access decision.
    Ask {
        can_remember: bool,
    },
}

/// A [`Verdict`], and the rule the audit log names for it. For [`Verdict::Ask`], that is the
/// rule the user's answer is logged under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Decision {
    pub verdict: Verdict,
    pub by: DecidingRule,
}

/// Decides `used` of the Entry `entry` by the pairing whose scope is `scope`, as the Vault is
/// at `now`, the Workspace's time.
pub(crate) fn decide(
    scope: &PairingScope<'_>,
    entry: EntryId,
    used: &Use<'_>,
    now: Timestamp,
) -> Decision {
    always_ask(scope, entry)
        .or_else(|| remembered_decision(scope, entry, used))
        .or_else(|| gateway_groups(used))
        .or_else(|| standing::decide(scope, entry, used, now))
        .unwrap_or_else(|| default_agent_policy(scope, used))
}

/// Always ask, for an Entry marked so: the user is asked, and the prompt doesn't offer to
/// remember the answer, since the next use must ask again.
fn always_ask(scope: &PairingScope<'_>, entry: EntryId) -> Option<Decision> {
    scope.settings().always_ask(entry).then_some(Decision {
        verdict: Verdict::Ask {
            can_remember: false,
        },
        by: DecidingRule::AlwaysAsk,
    })
}

/// The Agent access decision remembered for this use, if there is one.
fn remembered_decision(
    scope: &PairingScope<'_>,
    entry: EntryId,
    used: &Use<'_>,
) -> Option<Decision> {
    let Use::Agent(agent_use) = used else {
        return None;
    };
    let verdict = match scope
        .settings()
        .decision(entry, scope.pairing().id(), agent_use)?
    {
        // Remembered before keefast knew the program as a shell or interpreter: an allow would
        // let it run anything unasked, so it is ignored, while a deny is as safe as it was.
        AgentDecision::Allow if used.is_shell_or_interpreter() => return None,
        AgentDecision::Allow => Verdict::Allow,
        AgentDecision::Deny => Verdict::Deny,
    };
    Some(Decision {
        verdict,
        by: DecidingRule::AgentAccessDecision,
    })
}

/// A gateway's resolve: being in its Groups is the approval, so nothing is asked.
fn gateway_groups(used: &Use<'_>) -> Option<Decision> {
    matches!(used, Use::Resolve).then_some(Decision {
        verdict: Verdict::Allow,
        by: DecidingRule::GatewayGroups,
    })
}

/// The Default agent policy, when nothing else answered: it denies, or asks, and the user's
/// answer about a shell or an interpreter is never remembered. It never allows.
fn default_agent_policy(scope: &PairingScope<'_>, used: &Use<'_>) -> Decision {
    match scope.settings().default_agent_policy() {
        DefaultAgentPolicy::Deny => Decision {
            verdict: Verdict::Deny,
            by: DecidingRule::DefaultAgentPolicy,
        },
        DefaultAgentPolicy::Ask => Decision {
            verdict: Verdict::Ask {
                can_remember: !used.is_shell_or_interpreter(),
            },
            by: DecidingRule::Prompt,
        },
    }
}

/// What a write changes, as the write decision sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Written {
    /// A field of an Entry the pairing reads.
    Entry(EntryId),
    /// A new Entry in a Group the pairing reaches.
    NewIn(GroupId),
}

/// A write's [`Verdict`], and the rule the audit log names for it: none for a write directly in
/// the pairing's own subgroup, which logs none, as before there were rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WriteDecision {
    pub verdict: Verdict,
    pub by: Option<DecidingRule>,
}

impl From<Decision> for WriteDecision {
    fn from(decision: Decision) -> Self {
        Self {
            verdict: decision.verdict,
            by: Some(decision.by),
        }
    }
}

/// Decides a write of `written` by the pairing whose scope is `scope`, `own` saying whether it
/// is directly in the pairing's own subgroup, as the Vault is at `now`. The caller has checked
/// that the pairing may write there at all ([`PairingScope::may_write`]).
pub(crate) fn decide_write(
    scope: &PairingScope<'_>,
    written: Written,
    own: bool,
    now: Timestamp,
) -> WriteDecision {
    let always_asked = match written {
        Written::Entry(entry) => always_ask(scope, entry),
        Written::NewIn(_) => None,
    };
    always_asked
        .map(WriteDecision::from)
        .or_else(|| own_subgroup(own))
        .or_else(|| standing::decide_write(scope, written, now).map(WriteDecision::from))
        .unwrap_or_else(|| write_policy(scope))
}

/// A write directly in the pairing's own subgroup: its create right is the user's say-so.
fn own_subgroup(own: bool) -> Option<WriteDecision> {
    own.then_some(WriteDecision {
        verdict: Verdict::Allow,
        by: None,
    })
}

/// The Default agent policy for a write: it denies, or asks, never offering to remember.
fn write_policy(scope: &PairingScope<'_>) -> WriteDecision {
    match scope.settings().default_agent_policy() {
        DefaultAgentPolicy::Deny => WriteDecision {
            verdict: Verdict::Deny,
            by: Some(DecidingRule::DefaultAgentPolicy),
        },
        DefaultAgentPolicy::Ask => WriteDecision {
            verdict: Verdict::Ask {
                can_remember: false,
            },
            by: Some(DecidingRule::Prompt),
        },
    }
}
