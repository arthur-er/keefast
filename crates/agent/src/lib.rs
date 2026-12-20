//! Agents (ADR 0012): AI agents that reach a Vault's secrets through keefast's MCP server or
//! the `keefast-agent` command line, and the Headless host that serves a Vault to them.
//!
//! This crate sits on top of `keefast-workspace`, which stays the only owner of decrypted
//! Vaults: everything here reaches a Vault through a [`keefast_workspace::Workspace`]. It never
//! links Tauri or WebKit, so `keefast-agent` runs on a server without a display.
//!
//! # Modules
//!
//! - `session` (`AgentSession`) and `session/writes`: one Agent pairing's requests against a
//!   Workspace: listing, using and creating secrets.
//! - `settings`: the Agent settings a Vault keeps: Agent group, policy, pairings, decisions.
//! - `scope`: what one pairing, Agent or Gateway, reads and may write in a Vault.
//! - `decision`: the one decision that allows, denies or asks about a pairing's use of an Entry.
//! - `standing`: Standing approvals, which let a pairing use a Group's Entries unattended.
//! - `always_allow`: turning a Default agent policy of always allow, which an older keefast
//!   stored, into Standing approvals.
//! - `approver`: who is asked when a use needs the user's say; `approver_client`: the desktop's
//!   side of a Headless host's prompt stream.
//! - `audit`: the audit log of every list and use.
//! - `gateway` and `gateway/{items,session,writes}`: Gateway pairings (ADR 0015) and their
//!   rules; `gateway_endpoint`: their `/gateway/v1/` HTTP side.
//! - `host`: the Headless host (`keefast-agent serve`); `serve`: its MCP endpoint at `/mcp`;
//!   `listen`: where it listens, with what TLS; `trust`: which certificates clients trust.
//! - `oauth`: the OAuth authorization server for MCP clients; `oauth_endpoint`: its HTTP side.
//! - `pairing_request`: how a tool on another machine asks a Headless host for a pairing
//!   (`keefast-agent connect`); `pairing_request_endpoint`: its HTTP side;
//!   `pairing_request_client`: the requester's side, for the command and the desktop app.
//! - `admin`: the admin socket `keefast-agent unlock`, `lock` and `status` use.
//! - `local`: how `keefast-agent mcp`, `run` and `store` reach the desktop's in-app host.
//! - `http` and `hosts`: `http_request`, and the hosts an Entry allows it to reach.
//! - `run` and `programs`: `keefast-agent run`, and programs as decisions name them.
//! - `store`: `keefast-agent store`.
//! - `installed`: where the `keefast-agent` command is for Agents to run.
//! - `connect`: writing keefast into an AI tool's MCP config, and taking it out (Connect).
//! - `main.rs`: the `keefast-agent` command line.

pub mod admin;
mod always_allow;
pub mod approver;
pub mod approver_client;
pub mod audit;
pub mod connect;
mod decision;
pub mod gateway;
#[cfg(feature = "serve")]
pub mod gateway_endpoint;
pub mod host;
pub mod hosts;
pub mod http;
pub mod installed;
pub mod listen;
pub mod local;
mod names;
pub mod oauth;
#[cfg(feature = "serve")]
mod oauth_endpoint;
pub mod pairing_request;
pub mod pairing_request_client;
#[cfg(feature = "serve")]
mod pairing_request_endpoint;
pub mod programs;
pub mod run;
mod scope;
#[cfg(feature = "serve")]
pub mod serve;
mod session;
mod settings;
mod standing;
pub mod store;
pub mod trust;

pub use approver::{
    AgentPrompt, Approval, Approver, ApproverCredentials, ApproverHub, Ask, Asked, CallOff,
    CallOffOnDrop, ConsentAnswer, ConsentPrompt, HistoryDrop, MAX_WAITING_PROMPTS, NoApprover,
    WritePrompt,
};
pub use audit::{
    AuditAction, AuditEntry, AuditLog, AuditOutcome, AuditRecord, AuditSink, ClaimedFor,
    DecidingRule,
};
pub use scope::{
    GroupPathError, Lookup, PairingScope, ReachedGroup, Readable, ReferenceError, ScopeError,
    WHOLE_VAULT, group_at_path, group_path, hidden_group, in_hidden_group,
};
pub use session::{
    AgentError, AgentReply, AgentRequest, AgentSession, CreateEntry, SecretListing,
    SecretReference, SecretValue, ServesAgents, StoreSecret, UseSecrets, VaultAccess, WrittenEntry,
    pairings_reading,
};
pub use settings::{
    AgentAccessDecision, AgentCredential, AgentDecision, AgentPairing, AgentPairingId,
    AgentSettings, AgentSettingsError, AgentSettingsExt, AgentUse, CreatedAgentPairing,
    DefaultAgentPolicy, NeedsNewSubgroup, NewAgentPairing, PairingKind, TOKEN_PREFIX, token_hash,
};
pub use standing::{
    LATEST_END, StandingApproval, StandingApprovalItem, StandingApprovalsExt, reaches_group,
    unattended_groups, unattended_scope,
};
