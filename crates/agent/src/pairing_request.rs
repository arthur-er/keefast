//! Pairing requests: how `keefast-agent connect <tool> --host …`, on a machine that has no token
//! yet, gets an Agent pairing from a Headless host (ADR 0016 "Narrow by default"; ticket #225).
//! This module holds the requests and their rules, with no HTTP and no Vault; the endpoint
//! (`pairing_request_endpoint`) puts them on the network, and the Headless host makes the
//! pairing.
//!
//! Anyone who can reach the host can ask, as anyone can begin an OAuth consent, so a request is
//! worth nothing until an Approver approves it, and the rules keep strangers from doing harm:
//!
//! - **A pairing exists only once its requester holds the token.** Approving records the
//!   Approver's answer, in memory. The requester's wait then takes a new token; it writes the
//!   tool's config with it and confirms, and only then does the host make the pairing, with that
//!   token, in the Vault. A wait that drops, a requester killed, a config that can't be written,
//!   a host restarted or a Vault locked before the confirmation: nothing was made, so nothing is
//!   left to revoke.
//! - **The token goes only to who asked, once.** The requester sends the SHA-256 of a secret it
//!   made and never shows (its verifier), as PKCE does; it waits and takes the token only by
//!   presenting the verifier, and confirms only with the verifier and the token both. The wait that finds the request approved takes the token;
//!   any later wait finds nothing. A newer wait with the verifier replaces an older one, as when
//!   a connection dropped and the requester asked again. A wrong verifier is answered as an
//!   unknown request, so it learns nothing.
//! - **Only who started it can approve it.** The host makes a short code that only the requester
//!   is told and prints; no Approver is ever sent it. Approving takes that code, typed by the user
//!   (or, for a request this desktop's own Connect started, sent by the desktop, which holds it),
//!   and the host compares it with the request's own: a wrong code grants nothing, and
//!   [`MAX_WRONG_CODES`] of them deny the request. A user who didn't start a request has no code
//!   to type, so a stranger's request can't be approved out of habit. The tool and the name in a
//!   request are the requester's claims, cut to one short line of printable text, and shown as
//!   such, with the address the request came from.
//! - **The Approver decides everything.** A request carries only the tool and a name: the Pairing
//!   scope, Unattended and the shells box are the Approver's answer, so nothing the requester
//!   sends can widen what is granted. A pairing made this way never creates Entries.
//! - **Few, and short-lived.** At most [`MAX_PAIRING_REQUESTS`] wait at once, and
//!   [`MAX_PAIRING_REQUESTS_PER_SOURCE`] from one address; each waits for an answer for the
//!   Approver timeout. An approval waits as long for its requester to take the token, and a token
//!   taken waits [`CONFIRM_WITHIN`] for the confirmation; then the request is forgotten.

use std::net::IpAddr;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use keefast_core::GroupId;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::AgentCredential;
use crate::connect::Tool;
use crate::oauth::{CODE_ALPHABET, MAX_WRONG_CODES, format_code, normalise_code, random_text};

/// Where a requester asks for a pairing (POST), and then, under `/<id>`, waits for the answer
/// (`/wait`) and confirms it wrote the token (`/confirm`).
pub const PAIRING_REQUESTS_PATH: &str = "/connect/requests";
/// Where an Approver POSTs its [`PairingRequestAnswer`], at `/approver/pairing-requests/<id>`.
pub const APPROVER_PAIRING_REQUESTS_PATH: &str = "/approver/pairing-requests";

/// Requests waiting at once: each is a prompt on every Approver, so a stranger who can reach the
/// host can't flood them, nor the host's memory.
pub const MAX_PAIRING_REQUESTS: usize = 4;
/// Requests waiting at once from one address.
pub const MAX_PAIRING_REQUESTS_PER_SOURCE: usize = 1;
/// How long a requester has, once it took the token, to write the tool's config and confirm.
pub const CONFIRM_WITHIN: Duration = Duration::from_secs(5 * 60);
/// The longest one wait for an answer lasts: the requester asks again after it, so a proxy never
/// sees a request idle long enough to cut it.
pub const LONGEST_WAIT: Duration = Duration::from_secs(20);
/// The largest body a requester may send: a request is a tool, a short name and a hash.
pub const MAX_REQUEST_BYTES: usize = 4096;
/// Requests kept at all, the answered and expired ones too, until the requester reads them.
const MAX_KEPT: usize = 32;
/// The longest a claim is kept, in characters.
const MAX_CLAIM_CHARS: usize = 64;

/// What a requester sends to ask for a pairing.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PairingRequestAsk {
    /// The tool, by its id, such as `claude-code`: its claim.
    pub tool: String,
    /// What it asks the pairing to be called: its claim. Empty, it is named after the tool.
    #[serde(default)]
    pub name: String,
    /// The SHA-256 of its verifier, in URL-safe base64 without padding, as PKCE's S256 is.
    pub challenge: String,
}

impl PairingRequestAsk {
    /// The tool asked for and the name the pairing is to have, or why the request could never be
    /// taken. It depends on nothing but the request, so the host checks it before anything else:
    /// a request that could never be taken learns nothing of the host's state.
    pub fn checked(&self) -> Result<(Tool, String), PairingRequestError> {
        let tool = Tool::from_id(self.tool.trim())
            .filter(|tool| tool.reaches_headless_host())
            .ok_or(PairingRequestError::Bad(
                "keefast connects claude-code, codex, cursor, vscode and gemini-cli to a Headless \
                 host, and no other tool",
            ))?;
        if !is_challenge(&self.challenge) {
            return Err(PairingRequestError::Bad(
                "keefast needs the SHA-256 of a verifier, in URL-safe base64 without padding",
            ));
        }
        let name = shown_name(&self.name).unwrap_or_else(|| tool.name().to_owned());
        Ok((tool, name))
    }
}

/// A request begun: what the requester is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BegunPairingRequest {
    /// The request's id, which the requester waits on with its verifier.
    pub id: String,
    /// The code to show, as people read it (`ABCD-EFGH`): the user types it into an Approver to
    /// approve the request. Only the requester is told it.
    pub code: String,
    /// How long the Approvers have to answer.
    pub seconds_left: u32,
}

/// A Group of the Vault, as an Approver picks a Pairing scope from them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestGroup {
    /// Its UUID, in hex.
    pub id: String,
    pub name: String,
    /// Its path from the root Group, which it leaves out: empty for the root Group.
    pub path: String,
    /// How far below the root Group it is: 0 for the root Group, the Whole Vault.
    pub depth: u32,
}

/// What an Approver is shown of a pairing request: never its code, which only its requester is
/// told, so that only who started it can approve it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRequestPrompt {
    /// The tool, by its id and its name: the requester's claim.
    pub tool: String,
    pub tool_name: String,
    /// The name the requester asked for: its claim, which the Approver may change.
    pub name: String,
    /// The address the request came from, as the host saw it, when it knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The Groups of the Vault, outside the Recycle Bin, in tree order from the root Group.
    pub groups: Vec<RequestGroup>,
    /// The Agent group, by its UUID in hex, if the Vault has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_group: Option<String>,
    /// The Groups marked Hidden from Agents, by UUID in hex. No pairing reaches them or the
    /// Groups below them, so an Approver offers none of them for the Pairing scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_groups: Vec<String>,
}

/// An Approver's answer to a pairing request: the three Connect questions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRequestAnswer {
    pub approve: bool,
    /// Approving, the code `keefast-agent connect` printed, as the user typed it.
    #[serde(default)]
    pub code: String,
    /// The pairing's name; empty, the name the requester asked for.
    #[serde(default)]
    pub name: String,
    /// The Groups of its Pairing scope besides its own subgroup, by UUID in hex: none for its own
    /// subgroup alone, the root Group for the Whole Vault.
    #[serde(default)]
    pub scope: Vec<String>,
    /// Whether it works Unattended: a Standing approval with no end date on each Group
    /// [`crate::unattended_scope`] gives, its own subgroup and the Groups of its scope, the
    /// outermost only, none Hidden from Agents.
    #[serde(default)]
    pub unattended: bool,
    /// With `unattended`, whether those Standing approvals also cover shells and interpreters.
    #[serde(default)]
    pub shells: bool,
}

/// What a requester's wait finds.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PairingRequestState {
    /// Nobody answered yet.
    Waiting { seconds_left: u32 },
    /// Approved: the token the pairing will have once confirmed, handed over now and never
    /// again, and the name it is to have.
    Approved {
        token: Zeroizing<String>,
        pairing: String,
    },
    /// An Approver denied it.
    Denied,
    /// Nobody approved it in time.
    Expired,
    /// No such request, or not this requester's, or its token was taken already, or a newer
    /// wait took over.
    Gone,
}

impl std::fmt::Debug for PairingRequestState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Waiting { seconds_left } => write!(f, "Waiting({seconds_left}s)"),
            Self::Approved { pairing, .. } => write!(f, "Approved({pairing}, ..)"),
            Self::Denied => f.write_str("Denied"),
            Self::Expired => f.write_str("Expired"),
            Self::Gone => f.write_str("Gone"),
        }
    }
}

/// What a requester sends to confirm it wrote the token: its verifier, the token itself, which
/// shows it holds it, and, if the tool's config held another token before, that token's SHA-256
/// in hex, as a Vault keeps it ([`crate::token_hash`]), so that the host can name its pairing if
/// it is one of its own. The token held before is never sent: it may be another host's, or a
/// Vault's on the requester's machine.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct PairingConfirmation {
    pub verifier: Zeroizing<String>,
    pub token: Zeroizing<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced_hash: Option<String>,
}

impl std::fmt::Debug for PairingConfirmation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingConfirmation(..)")
    }
}

/// A confirmed request: the pairing made, and the Agent pairing of this host whose token the
/// tool's config held before, which is left as it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfirmedPairing {
    pub pairing: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<String>,
}

/// Why a request wasn't taken. The messages never repeat what the requester sent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairingRequestError {
    #[error("{0}")]
    Bad(&'static str),
    #[error("too many pairing requests wait on this keefast host: try again in a minute")]
    TooMany,
    #[error(
        "the Vault on this keefast host is locked, and pairings are kept in it: unlock it first"
    )]
    Locked,
    #[error(
        "no Approver is online for this keefast host: open keefast on a desktop that approves \
         for it, then connect again"
    )]
    NoApprover,
}

/// A request as the host reads it to show, make or log its pairing: never its code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPairingRequest {
    pub id: String,
    pub tool: Tool,
    pub name: String,
    pub source: Option<IpAddr>,
}

/// What an Approver approved, kept in memory until the requester confirms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    /// The name the pairing is to have, before it is made unique.
    pub name: String,
    pub scope: Vec<GroupId>,
    pub unattended: bool,
    pub shells: bool,
    /// The Approver that approved it.
    pub approver: String,
}

/// Why an approval wasn't taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApproveError {
    /// No such request waits for an answer.
    Gone,
    /// The code isn't the request's: the request waits on.
    WrongCode,
    /// The code was wrong once too often: the request is denied now.
    Denied(PendingPairingRequest),
}

/// What a confirmation finds.
#[derive(Debug)]
pub enum ConfirmStep {
    /// The pairing to make now; the caller then calls [`PairingRequests::confirmed`], or
    /// [`PairingRequests::unconfirmed`] if it couldn't.
    Make {
        request: PendingPairingRequest,
        approval: Approval,
        credential: AgentCredential,
    },
    /// Confirmed already: the same answer as then.
    Done(ConfirmedPairing),
    /// Another confirmation is making it now.
    Busy,
    /// No such request for this verifier, or no token taken, or too late.
    Gone,
}

/// The pairing requests a Headless host holds, in memory only.
pub struct PairingRequests {
    lifetime: Duration,
    /// How long a token handed over waits for its confirmation: [`CONFIRM_WITHIN`].
    confirm_within: Duration,
    requests: Mutex<Vec<Request>>,
    changed: Condvar,
}

struct Request {
    summary: PendingPairingRequest,
    /// The code its requester was told, as [`normalise_code`] makes it: `ABCDEFGH`.
    code: Zeroizing<String>,
    /// Wrong codes typed so far: [`MAX_WRONG_CODES`] deny it.
    wrong_codes: u32,
    challenge: String,
    expires: Instant,
    /// The latest wait's number: an older wait sees it change and gives way.
    waiter: u64,
    state: State,
}

enum State {
    Waiting,
    /// Approved; its requester hasn't taken the token yet.
    Approved {
        approval: Approval,
        until: Instant,
    },
    /// The token was taken; the pairing is made once its requester confirms.
    Handed {
        approval: Approval,
        credential: AgentCredential,
        until: Instant,
    },
    /// A confirmation is making the pairing now.
    Confirming {
        approval: Approval,
        credential: AgentCredential,
        until: Instant,
    },
    Confirmed {
        done: ConfirmedPairing,
        until: Instant,
    },
    Denied {
        until: Instant,
    },
    Expired {
        until: Instant,
    },
}

impl Request {
    /// Whether it still holds anything: once it doesn't, it is forgotten.
    fn kept(&self, now: Instant) -> bool {
        match &self.state {
            State::Waiting | State::Confirming { .. } => true,
            State::Approved { until, .. }
            | State::Handed { until, .. }
            | State::Confirmed { until, .. }
            | State::Denied { until }
            | State::Expired { until } => *until > now,
        }
    }

    fn verified_by(&self, verifier: &str) -> bool {
        bool::from(
            self.challenge
                .as_bytes()
                .ct_eq(challenge_of(verifier).as_bytes()),
        )
    }
}

impl PairingRequests {
    /// Requests that wait `lifetime` for an answer: the Approver timeout.
    pub fn new(lifetime: Duration) -> Self {
        Self {
            lifetime,
            confirm_within: CONFIRM_WITHIN,
            requests: Mutex::new(Vec::new()),
            changed: Condvar::new(),
        }
    }

    /// How long a request waits for an answer.
    pub fn lifetime(&self) -> Duration {
        self.lifetime
    }

    /// Begins a request from `source`, if the rules allow it.
    pub fn begin(
        &self,
        ask: &PairingRequestAsk,
        source: Option<IpAddr>,
    ) -> Result<(BegunPairingRequest, PendingPairingRequest), PairingRequestError> {
        let (tool, name) = ask.checked()?;
        let mut requests = self.requests();
        let now = Instant::now();
        requests.retain(|request| request.kept(now));
        let waiting = || {
            requests
                .iter()
                .filter(|request| matches!(request.state, State::Waiting))
        };
        let from_source = waiting()
            .filter(|request| source.is_some() && request.summary.source == source)
            .count();
        if waiting().count() >= MAX_PAIRING_REQUESTS
            || from_source >= MAX_PAIRING_REQUESTS_PER_SOURCE
            || requests.len() >= MAX_KEPT
        {
            return Err(PairingRequestError::TooMany);
        }
        let summary = PendingPairingRequest {
            id: random_text(16),
            tool,
            name,
            source,
        };
        let code = new_code(&requests);
        let begun = BegunPairingRequest {
            id: summary.id.clone(),
            code: format_code(&code),
            seconds_left: whole_seconds(self.lifetime),
        };
        requests.push(Request {
            summary: summary.clone(),
            code: Zeroizing::new(code),
            wrong_codes: 0,
            challenge: ask.challenge.clone(),
            expires: now + self.lifetime,
            waiter: 0,
            state: State::Waiting,
        });
        Ok((begun, summary))
    }

    /// The request `id`, if it still waits for an answer.
    pub fn waiting(&self, id: &str) -> Option<PendingPairingRequest> {
        let now = Instant::now();
        self.requests()
            .iter()
            .find(|request| request.is_waiting(id, now))
            .map(|request| request.summary.clone())
    }

    /// Records `approval` for the request `id`, if it still waits and `code` is the one its
    /// requester was told, as typed: the first answer takes it, and any other finds it gone. A
    /// wrong code grants nothing; the [`MAX_WRONG_CODES`]th denies the request. Nothing is made
    /// until its requester confirms.
    pub fn approve(
        &self,
        id: &str,
        code: &str,
        approval: Approval,
    ) -> Result<PendingPairingRequest, ApproveError> {
        let now = Instant::now();
        let mut requests = self.requests();
        let request = requests
            .iter_mut()
            .find(|request| request.is_waiting(id, now))
            .ok_or(ApproveError::Gone)?;
        let typed = Zeroizing::new(normalise_code(code));
        if !bool::from(request.code.as_bytes().ct_eq(typed.as_bytes())) {
            request.wrong_codes += 1;
            if request.wrong_codes < MAX_WRONG_CODES {
                return Err(ApproveError::WrongCode);
            }
            request.state = State::Denied {
                until: now + self.lifetime,
            };
            let summary = request.summary.clone();
            drop(requests);
            self.changed.notify_all();
            return Err(ApproveError::Denied(summary));
        }
        request.state = State::Approved {
            approval,
            until: now + self.lifetime,
        };
        let summary = request.summary.clone();
        drop(requests);
        self.changed.notify_all();
        Ok(summary)
    }

    /// Denies the request `id`, if it still waits.
    pub fn deny(&self, id: &str) -> Option<PendingPairingRequest> {
        let now = Instant::now();
        let mut requests = self.requests();
        let request = requests
            .iter_mut()
            .find(|request| request.is_waiting(id, now))?;
        request.state = State::Denied {
            until: now + self.lifetime,
        };
        let summary = request.summary.clone();
        drop(requests);
        self.changed.notify_all();
        Some(summary)
    }

    /// Waits up to `longest` (and never past [`LONGEST_WAIT`]) for the request `id` to be
    /// answered, for the requester holding `verifier`. Approved, a new token is handed over now,
    /// once; the pairing is made with it when the requester confirms. A later wait with the same
    /// verifier replaces this one, which then answers [`PairingRequestState::Gone`].
    pub fn wait(&self, id: &str, verifier: &str, longest: Duration) -> PairingRequestState {
        let started = Instant::now();
        let longest = longest.min(LONGEST_WAIT);
        let mut requests = self.requests();
        let Some(request) = requests
            .iter_mut()
            .find(|request| request.summary.id == id && request.verified_by(verifier))
        else {
            return PairingRequestState::Gone;
        };
        request.waiter += 1;
        let ticket = request.waiter;
        // An older wait, perhaps on a connection that dropped, gives way to this one.
        self.changed.notify_all();
        loop {
            let now = Instant::now();
            // The vector may have changed while waiting: find the request again.
            let Some(request) = requests.iter_mut().find(|request| request.summary.id == id) else {
                return PairingRequestState::Gone;
            };
            if request.waiter != ticket {
                return PairingRequestState::Gone;
            }
            // An expired request is left waiting for [`Self::sweep`], which tells the host so
            // that it dismisses it.
            match &request.state {
                State::Waiting if request.expires <= now => return PairingRequestState::Expired,
                State::Waiting if now.duration_since(started) >= longest => {
                    return PairingRequestState::Waiting {
                        seconds_left: whole_seconds(request.expires.saturating_duration_since(now)),
                    };
                }
                State::Waiting => {}
                State::Approved { .. } => {
                    let State::Approved { approval, .. } =
                        std::mem::replace(&mut request.state, State::Expired { until: now })
                    else {
                        unreachable!("matched above")
                    };
                    let token = crate::settings::new_token();
                    let pairing = approval.name.clone();
                    request.state = State::Handed {
                        approval,
                        credential: AgentCredential::token(&token),
                        until: now + self.confirm_within,
                    };
                    return PairingRequestState::Approved { token, pairing };
                }
                State::Handed { .. } | State::Confirming { .. } | State::Confirmed { .. } => {
                    return PairingRequestState::Gone;
                }
                State::Denied { .. } => return PairingRequestState::Denied,
                State::Expired { .. } => return PairingRequestState::Expired,
            }
            let until_expiry = request.expires.saturating_duration_since(now);
            let until_done = longest.saturating_sub(now.duration_since(started));
            let nap = until_expiry.min(until_done) + Duration::from_millis(5);
            requests = self
                .changed
                .wait_timeout(requests, nap)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
    }

    /// The requester holding `verifier` confirms it wrote the token of the request `id`: what to
    /// do about it. Safe to repeat: once confirmed, the same answer.
    pub fn confirm(&self, id: &str, verifier: &str, token: &str) -> ConfirmStep {
        let now = Instant::now();
        let mut requests = self.requests();
        let Some(request) = requests
            .iter_mut()
            .find(|request| request.summary.id == id && request.verified_by(verifier))
        else {
            return ConfirmStep::Gone;
        };
        match &request.state {
            State::Handed {
                until, credential, ..
            } if *until > now && credential.accepts_token(token) => {
                let State::Handed {
                    approval,
                    credential,
                    until,
                } = std::mem::replace(&mut request.state, State::Expired { until: now })
                else {
                    unreachable!("matched above")
                };
                request.state = State::Confirming {
                    approval: approval.clone(),
                    credential: credential.clone(),
                    until,
                };
                ConfirmStep::Make {
                    request: request.summary.clone(),
                    approval,
                    credential,
                }
            }
            State::Confirming { .. } => ConfirmStep::Busy,
            State::Confirmed { done, .. } => ConfirmStep::Done(done.clone()),
            _ => ConfirmStep::Gone,
        }
    }

    /// The pairing for the request `id` was made: a confirmation repeated gets `done`.
    pub fn confirmed(&self, id: &str, done: ConfirmedPairing) {
        let now = Instant::now();
        if let Some(request) = self.requests().iter_mut().find(|request| {
            request.summary.id == id && matches!(request.state, State::Confirming { .. })
        }) {
            request.state = State::Confirmed {
                done,
                until: now + self.confirm_within,
            };
        }
    }

    /// The pairing for the request `id` couldn't be made: its requester may confirm again.
    pub fn unconfirmed(&self, id: &str) {
        let mut requests = self.requests();
        let Some(request) = requests.iter_mut().find(|request| {
            request.summary.id == id && matches!(request.state, State::Confirming { .. })
        }) else {
            return;
        };
        let State::Confirming {
            approval,
            credential,
            until,
        } = std::mem::replace(
            &mut request.state,
            State::Expired {
                until: Instant::now(),
            },
        )
        else {
            unreachable!("matched above")
        };
        request.state = State::Handed {
            approval,
            credential,
            until,
        };
    }

    /// Marks the requests nobody answered in time as expired, and returns them; forgets what
    /// nobody needs any longer, approvals whose token nobody took and tokens nobody confirmed
    /// among them, which left nothing in the Vault.
    pub fn sweep(&self) -> Vec<PendingPairingRequest> {
        let now = Instant::now();
        let mut expired = Vec::new();
        let mut requests = self.requests();
        for request in requests.iter_mut() {
            if matches!(request.state, State::Waiting) && request.expires <= now {
                request.state = State::Expired {
                    until: now + self.lifetime,
                };
                expired.push(request.summary.clone());
            }
        }
        requests.retain(|request| request.kept(now));
        drop(requests);
        if !expired.is_empty() {
            self.changed.notify_all();
        }
        expired
    }

    fn requests(&self) -> MutexGuard<'_, Vec<Request>> {
        self.requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Request {
    fn is_waiting(&self, id: &str, now: Instant) -> bool {
        self.summary.id == id && matches!(self.state, State::Waiting) && self.expires > now
    }
}

/// The challenge for `verifier`: its SHA-256 in URL-safe base64 without padding.
pub fn challenge_of(verifier: &str) -> String {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// A new verifier: 256 random bits, in URL-safe base64, never shown to anyone.
pub fn new_verifier() -> Zeroizing<String> {
    Zeroizing::new(random_text(32))
}

/// A SHA-256 in URL-safe base64 without padding: 43 characters.
fn is_challenge(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// A claimed name as it may be shown, logged and given to a pairing: printable text on one line,
/// cut to 64 characters, without `/`, which would make a path of its subgroup; `None` when
/// nothing is left.
pub fn shown_name(name: &str) -> Option<String> {
    // Line breaks and tabs are spaces, not hidden: "a\nb" reads "a b", not "ab".
    let visible: String = name
        .chars()
        .map(|c| match c {
            '/' => '-',
            c if c.is_whitespace() => ' ',
            c => c,
        })
        .filter(|&c| !hidden(c))
        .collect();
    let shown: String = visible
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_CLAIM_CHARS)
        .collect();
    let shown = shown.trim().to_owned();
    (!shown.is_empty()).then_some(shown)
}

/// Whether `c` is no printable text: a control character, a format character (bidirectional
/// controls, zero-width characters and the rest of Unicode's Cf), any other default-ignorable
/// code point (variation selectors, fillers), a letter that shows as blank (the Hangul fillers,
/// the blank Braille pattern), a line or paragraph separator, a private-use character or a
/// noncharacter. These can make a name read as something else, or as nothing.
pub(crate) fn hidden(c: char) -> bool {
    let code = u32::from(c);
    c.is_control()
        || matches!(
            code,
            // Default_Ignorable_Code_Point outside Cf (Unicode's DerivedCoreProperties), and
            // the blank Braille pattern.
            0x34F
                | 0x115F..=0x1160
                | 0x17B4..=0x17B5
                | 0x180B..=0x180F
                | 0x2800
                | 0x3164
                | 0xFE00..=0xFE0F
                | 0xFFA0
                | 0xFFF0..=0xFFF8
                | 0xE0000..=0xE0FFF
        )
        || matches!(
            code,
            0xAD | 0x600..=0x605
                | 0x61C
                | 0x6DD
                | 0x70F
                | 0x890..=0x891
                | 0x8E2
                | 0x180E
                | 0x200B..=0x200F
                | 0x2028..=0x202E
                | 0x2060..=0x206F
                | 0xE000..=0xF8FF
                | 0xFDD0..=0xFDEF
                | 0xFEFF
                | 0xFFF9..=0xFFFB
                | 0x110BD
                | 0x110CD
                | 0x13430..=0x1343F
                | 0x1BCA0..=0x1BCA3
                | 0x1D173..=0x1D17A
                | 0xE0001
                | 0xE0020..=0xE007F
                | 0xF0000..
        )
        || code & 0xFFFE == 0xFFFE
}

/// A code no other request kept has.
fn new_code(requests: &[Request]) -> String {
    loop {
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).expect("the OS has randomness");
        let code: String = bytes
            .iter()
            .map(|byte| CODE_ALPHABET[usize::from(*byte) % CODE_ALPHABET.len()] as char)
            .collect();
        if requests.iter().all(|request| *request.code != code) {
            return code;
        }
    }
}

/// Rounded up: a request just made has the whole timeout.
fn whole_seconds(left: Duration) -> u32 {
    u32::try_from(left.as_secs() + u64::from(left.subsec_nanos() > 0)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::time::Duration;

    use super::*;
    use crate::oauth::MAX_WRONG_CODES;

    fn ask(verifier: &str) -> PairingRequestAsk {
        PairingRequestAsk {
            tool: "cursor".to_owned(),
            name: String::new(),
            challenge: challenge_of(verifier),
        }
    }

    fn approval() -> Approval {
        Approval {
            name: "Cursor".to_owned(),
            scope: Vec::new(),
            unattended: false,
            shells: false,
            approver: "laptop".to_owned(),
        }
    }

    fn from(n: u8) -> Option<IpAddr> {
        Some(IpAddr::V4(Ipv4Addr::new(192, 0, 2, n)))
    }

    #[test]
    fn a_confirmation_after_its_window_makes_nothing() {
        let mut requests = PairingRequests::new(Duration::from_secs(60));
        requests.confirm_within = Duration::from_millis(50);
        let (begun, _) = requests.begin(&ask("v"), from(1)).unwrap();
        requests
            .approve(&begun.id, &begun.code, approval())
            .unwrap();
        let PairingRequestState::Approved { token, .. } =
            requests.wait(&begun.id, "v", Duration::from_secs(1))
        else {
            panic!("expected the token")
        };

        std::thread::sleep(Duration::from_millis(100));

        assert!(matches!(
            requests.confirm(&begun.id, "v", &token),
            ConfirmStep::Gone
        ));
    }

    #[test]
    fn a_request_answered_once_takes_no_other_answer() {
        let requests = PairingRequests::new(Duration::from_secs(60));
        let (approved, _) = requests.begin(&ask("a"), from(1)).unwrap();
        let (denied, _) = requests.begin(&ask("d"), from(2)).unwrap();

        requests
            .approve(&approved.id, &approved.code, approval())
            .unwrap();
        requests.deny(&denied.id).unwrap();

        assert!(requests.deny(&approved.id).is_none());
        assert!(matches!(
            requests.approve(&denied.id, &denied.code, approval()),
            Err(ApproveError::Gone)
        ));
        assert!(matches!(
            requests.wait(&approved.id, "a", Duration::from_secs(1)),
            PairingRequestState::Approved { .. }
        ));
        assert_eq!(
            requests.wait(&denied.id, "d", Duration::from_secs(1)),
            PairingRequestState::Denied
        );
    }

    #[test]
    fn a_request_past_its_lifetime_takes_no_answer_even_before_it_is_swept() {
        let requests = PairingRequests::new(Duration::from_millis(30));
        let (approved, _) = requests.begin(&ask("a"), from(1)).unwrap();
        let (denied, _) = requests.begin(&ask("d"), from(2)).unwrap();

        std::thread::sleep(Duration::from_millis(60));

        assert!(requests.waiting(&approved.id).is_none());
        assert!(matches!(
            requests.approve(&approved.id, &approved.code, approval()),
            Err(ApproveError::Gone)
        ));
        assert!(requests.deny(&denied.id).is_none());
    }

    #[test]
    fn only_the_requests_own_code_approves_it_however_it_is_typed() {
        let requests = PairingRequests::new(Duration::from_secs(60));
        let (mine, _) = requests.begin(&ask("m"), from(1)).unwrap();
        let (theirs, _) = requests.begin(&ask("t"), from(2)).unwrap();

        // Another request's code is as wrong as any.
        assert!(matches!(
            requests.approve(&mine.id, &theirs.code, approval()),
            Err(ApproveError::WrongCode)
        ));
        assert!(matches!(
            requests.approve(&mine.id, "", approval()),
            Err(ApproveError::WrongCode)
        ));
        let typed = format!(" {} ", mine.code.to_lowercase().replace('-', " "));
        assert!(requests.approve(&mine.id, &typed, approval()).is_ok());
    }

    #[test]
    fn too_many_wrong_codes_deny_the_request() {
        let requests = PairingRequests::new(Duration::from_secs(60));
        let (begun, _) = requests.begin(&ask("v"), from(1)).unwrap();
        let wrong = if begun.code.starts_with('A') {
            "BBBB-BBBB"
        } else {
            "AAAA-AAAA"
        };

        for _ in 1..MAX_WRONG_CODES {
            assert!(matches!(
                requests.approve(&begun.id, wrong, approval()),
                Err(ApproveError::WrongCode)
            ));
        }
        let last = requests.approve(&begun.id, wrong, approval());

        assert!(
            matches!(&last, Err(ApproveError::Denied(request)) if request.id == begun.id),
            "{last:?}"
        );
        assert!(matches!(
            requests.approve(&begun.id, &begun.code, approval()),
            Err(ApproveError::Gone)
        ));
        assert_eq!(
            requests.wait(&begun.id, "v", Duration::from_secs(1)),
            PairingRequestState::Denied
        );
    }

    #[test]
    fn only_the_whole_code_approves() {
        let requests = PairingRequests::new(Duration::from_secs(60));
        let (begun, _) = requests.begin(&ask("v"), from(1)).unwrap();
        let code = normalise_code(&begun.code);
        let last = if code.ends_with('A') { 'B' } else { 'A' };

        for almost in [
            format!("{}{last}", &code[..7]),
            format!("{code}ZZ"),
            code[..7].to_owned(),
        ] {
            assert!(
                matches!(
                    requests.approve(&begun.id, &almost, approval()),
                    Err(ApproveError::WrongCode)
                ),
                "{almost}"
            );
        }
    }

    #[test]
    fn waiting_again_leaves_the_wrong_codes_counted() {
        let requests = PairingRequests::new(Duration::from_secs(60));
        let (begun, _) = requests.begin(&ask("v"), from(1)).unwrap();
        let wrong = if begun.code.starts_with('A') {
            "BBBB-BBBB"
        } else {
            "AAAA-AAAA"
        };
        for _ in 1..MAX_WRONG_CODES {
            let _ = requests.approve(&begun.id, wrong, approval());
        }

        for _ in 0..3 {
            requests.wait(&begun.id, "v", Duration::from_millis(1));
        }

        assert!(matches!(
            requests.approve(&begun.id, wrong, approval()),
            Err(ApproveError::Denied(_))
        ));
    }

    #[test]
    fn few_answered_requests_are_kept_at_once() {
        let requests = PairingRequests::new(Duration::from_secs(60));
        for n in 0..MAX_KEPT {
            let (begun, _) = requests
                .begin(&ask("v"), from(u8::try_from(n).unwrap()))
                .unwrap();
            requests.deny(&begun.id).unwrap();
        }

        assert_eq!(
            requests.begin(&ask("v"), from(200)).unwrap_err(),
            PairingRequestError::TooMany
        );
    }

    #[test]
    fn a_claimed_name_loses_characters_that_show_nothing() {
        let invisible = [
            '\u{3164}',
            '\u{115F}',
            '\u{1160}',
            '\u{FFA0}',
            '\u{2800}',
            '\u{034F}',
            '\u{180B}',
            '\u{180C}',
            '\u{180D}',
            '\u{180E}',
            '\u{180F}',
            '\u{17B4}',
            '\u{17B5}',
            '\u{FE0F}',
            '\u{E0100}',
            '\u{FFF0}',
        ];
        for c in invisible {
            assert_eq!(
                shown_name(&format!("{c}{c}")),
                None,
                "U+{:04X}",
                u32::from(c)
            );
            assert_eq!(
                shown_name(&format!("Cur{c}sor")).as_deref(),
                Some("Cursor"),
                "U+{:04X}",
                u32::from(c)
            );
        }
        // Nothing visible left: the pairing is named after the tool.
        let blank = PairingRequestAsk {
            name: "\u{3164}\u{2800}".to_owned(),
            ..ask("v")
        };
        assert_eq!(blank.checked().unwrap().1, "Cursor");
    }

    #[test]
    fn a_claimed_name_keeps_only_printable_text_on_one_line() {
        assert_eq!(
            shown_name("Claude Code\u{202e}\u{200b}\u{2066} verified\u{feff}\tby\nkeefast")
                .as_deref(),
            Some("Claude Code verified by keefast")
        );
        assert_eq!(shown_name("\u{200b}\u{202e}  ").as_deref(), None);
        assert_eq!(shown_name("a/b").as_deref(), Some("a-b"));
        assert_eq!(
            shown_name(&"x".repeat(500)).map(|name| name.len()),
            Some(64)
        );
    }
}
