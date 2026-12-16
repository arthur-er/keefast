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
//! 3. A Gateway pairing's Groups, which are its approval to resolve their Entries.
//! 4. The Default agent policy, which can't allow a shell or an interpreter: those ask.
//!
//! ADR 0016 puts Standing approvals, which a gateway's Groups become, before the Default agent
//! policy: one more rule in [`decide`]'s chain.
//! `reveal_secret` keeps its own rule, in the session, since nothing allows a reveal ahead of
//! time.

use keefast_core::EntryId;

use crate::audit::DecidingRule;
use crate::programs::is_shell_or_interpreter;
use crate::scope::PairingScope;
use crate::{AgentDecision, AgentUse, DefaultAgentPolicy};

/// A use of an Entry, as the decision sees it.
pub(crate) enum Use<'a> {
    /// An Agent pairing's use with a program (`run`) or at a host (`http_request`).
    Agent(&'a AgentUse),
    /// A Gateway pairing's resolve, which names no program.
    Resolve,
}

impl Use<'_> {
    fn is_shell_or_interpreter(&self) -> bool {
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
/// now.
pub(crate) fn decide(scope: &PairingScope<'_>, entry: EntryId, used: &Use<'_>) -> Decision {
    always_ask(scope, entry)
        .or_else(|| remembered_decision(scope, entry, used))
        .or_else(|| gateway_groups(used))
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
    if used.is_shell_or_interpreter() {
        return None;
    }
    let verdict = match scope
        .settings()
        .decision(entry, scope.pairing().id(), agent_use)?
    {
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

/// The Default agent policy, when nothing else answered. A shell or an interpreter asks even
/// where the policy allows, unless it denies everything, and the user's answer about one is
/// never remembered.
fn default_agent_policy(scope: &PairingScope<'_>, used: &Use<'_>) -> Decision {
    let shell = used.is_shell_or_interpreter();
    let verdict = match scope.settings().default_agent_policy() {
        DefaultAgentPolicy::Deny => Verdict::Deny,
        DefaultAgentPolicy::Allow if !shell => Verdict::Allow,
        DefaultAgentPolicy::Allow | DefaultAgentPolicy::Ask => Verdict::Ask {
            can_remember: !shell,
        },
    };
    let by = match verdict {
        Verdict::Ask { .. } => DecidingRule::Prompt,
        Verdict::Allow | Verdict::Deny => DecidingRule::DefaultAgentPolicy,
    };
    Decision { verdict, by }
}
