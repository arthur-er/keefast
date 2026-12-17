//! Pairing requests: how `keefast-agent connect <tool> --host …`, on a machine that has no token
//! yet, gets an Agent pairing from a Headless host (ADR 0016 "Narrow by default"; spec #213
//! stories 60 to 64). This module holds the requests waiting and their rules, with no HTTP and no
//! Vault; the endpoint (`pairing_request_endpoint`) puts them on the network, and the Headless
//! host makes the pairing.
//!
//! Anyone who can reach the host can ask, as anyone can begin an OAuth consent, so a request is
//! worth nothing until an Approver approves it, and the rules keep strangers from doing harm:
//!
//! - **Nothing is stored until approved.** A request lives in memory only. No pairing exists, and
//!   nothing is written to the Vault, until an Approver approves it.
//! - **The token goes only to who asked, once.** The requester sends the SHA-256 of a secret it
//!   made and never shows (its verifier), as PKCE does; it waits for the answer, and receives the
//!   token, only by presenting the verifier. The first wait that finds the request approved takes
//!   the token, which the host then forgets; any later wait finds nothing. A wrong verifier is
//!   answered as an unknown request, so it learns nothing.
//! - **The code is for comparing, not a secret.** The host makes a short code that the requester
//!   shows and the Approver shows beside the request, so the user approves only the request they
//!   started. The tool and the name in a request are the requester's claims, and are shown as
//!   such, with the address the request came from.
//! - **The Approver decides everything.** A request carries only the tool and a name: the Pairing
//!   scope, Unattended and the shells box are the Approver's answer, so nothing the requester
//!   sends can widen what is granted. A pairing made this way never creates Entries.
//! - **Few, and short-lived.** At most [`MAX_PAIRING_REQUESTS`] wait at once, and
//!   [`MAX_PAIRING_REQUESTS_PER_SOURCE`] from one address; each expires with the Approver timeout.
//!   One wait at a time per request holds a thread, for at most [`LONGEST_WAIT`].
//! - **Undo, briefly.** If the requester can't write the tool's config once it has the token, it
//!   may ask, with the same verifier and within [`UNDO_LIFETIME`], for the pairing to be revoked.
//!   A token approved but never taken is revoked by the host once the request's time is up.

use std::net::IpAddr;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::AgentPairingId;
use crate::connect::Tool;
use crate::oauth::{CODE_ALPHABET, format_code, random_text};

/// Where a requester asks for a pairing (POST), and then, under `/<id>`, waits for the answer
/// (`/wait`) and undoes it (`/undo`).
pub const PAIRING_REQUESTS_PATH: &str = "/connect/requests";
/// Where an Approver POSTs its [`PairingRequestAnswer`], at `/approver/pairing-requests/<id>`.
pub const APPROVER_PAIRING_REQUESTS_PATH: &str = "/approver/pairing-requests";

/// Requests waiting at once: each is a prompt on every Approver, so a stranger who can reach the
/// host can't flood them, nor the host's memory.
pub const MAX_PAIRING_REQUESTS: usize = 4;
/// Requests waiting at once from one address.
pub const MAX_PAIRING_REQUESTS_PER_SOURCE: usize = 1;
/// How long a requester may ask for its pairing to be revoked once it took the token.
pub const UNDO_LIFETIME: Duration = Duration::from_secs(5 * 60);
/// The longest one wait for an answer lasts: the requester asks again after it, so a proxy never
/// sees a request idle long enough to cut it.
pub const LONGEST_WAIT: Duration = Duration::from_secs(20);
/// Requests kept at all, the answered and expired ones too, until the requester reads them.
const MAX_KEPT: usize = 32;
/// The longest name a request is shown with, in characters.
const MAX_NAME_CHARS: usize = 64;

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

/// A request begun: what the requester is told.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BegunPairingRequest {
    /// The request's id, which the requester waits on with its verifier.
    pub id: String,
    /// The code to show, as people read it (`ABCD-EFGH`): the Approver shows the same one.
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

/// What an Approver is shown of a pairing request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRequestPrompt {
    /// The code the requester shows, as people read it.
    pub code: String,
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
}

/// An Approver's answer to a pairing request: the three Connect questions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairingRequestAnswer {
    pub approve: bool,
    /// The pairing's name; empty, the name the requester asked for.
    #[serde(default)]
    pub name: String,
    /// The Groups of its Pairing scope besides its own subgroup, by UUID in hex: none for its own
    /// subgroup alone, the root Group for the Whole Vault.
    #[serde(default)]
    pub scope: Vec<String>,
    /// Whether it works unattended: a Standing approval with no end date on each Group of its
    /// scope, or on its own subgroup when it has none.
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
    /// Approved: the pairing's token, handed over now and never again.
    Approved {
        token: Zeroizing<String>,
        pairing: String,
    },
    /// An Approver denied it.
    Denied,
    /// Nobody approved it in time.
    Expired,
    /// No such request, or not this requester's, or its token was taken already.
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

/// Why a request wasn't taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PairingRequestError {
    #[error("{0}")]
    Bad(String),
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

/// A request waiting, answered or expired, as the host reads it to make or log its pairing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPairingRequest {
    pub id: String,
    pub code: String,
    pub tool: Tool,
    pub name: String,
    pub source: Option<IpAddr>,
}

/// What [`PairingRequests::sweep`] found: requests that expired unanswered, and pairings whose
/// token nobody took, which the host revokes.
#[derive(Debug, Default)]
pub struct Swept {
    pub expired: Vec<PendingPairingRequest>,
    pub untaken: Vec<(PendingPairingRequest, AgentPairingId)>,
}

/// The pairing requests a Headless host holds, in memory only.
pub struct PairingRequests {
    lifetime: Duration,
    requests: Mutex<Vec<Request>>,
    changed: Condvar,
}

struct Request {
    summary: PendingPairingRequest,
    challenge: String,
    expires: Instant,
    /// Whether a wait is on it now: one at a time.
    waited_on: bool,
    state: State,
}

enum State {
    Waiting,
    Approved {
        token: Zeroizing<String>,
        pairing: AgentPairingId,
        pairing_name: String,
        /// When the pairing is revoked if nobody took the token.
        until: Instant,
    },
    /// The token was taken; the requester may undo it until then.
    Taken {
        pairing: AgentPairingId,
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
            State::Waiting | State::Approved { .. } => true,
            State::Taken { until, .. } | State::Denied { until } | State::Expired { until } => {
                *until > now
            }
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
    /// Requests that expire after `lifetime`: the Approver timeout.
    pub fn new(lifetime: Duration) -> Self {
        Self {
            lifetime,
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
        let tool = Tool::from_id(ask.tool.trim()).ok_or_else(|| {
            PairingRequestError::Bad(format!(
                "keefast doesn't know the tool {:?}: give one of {}",
                ask.tool,
                tool_ids()
            ))
        })?;
        if !tool.reaches_headless_host() {
            return Err(PairingRequestError::Bad(format!(
                "{} can't reach a Headless host from its config",
                tool.name()
            )));
        }
        if !is_challenge(&ask.challenge) {
            return Err(PairingRequestError::Bad(
                "keefast needs the SHA-256 of a verifier, in URL-safe base64 without padding"
                    .to_owned(),
            ));
        }
        let name = shown_name(&ask.name).unwrap_or_else(|| tool.name().to_owned());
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
            code: new_code(&requests),
            tool,
            name,
            source,
        };
        requests.push(Request {
            summary: summary.clone(),
            challenge: ask.challenge.clone(),
            expires: now + self.lifetime,
            waited_on: false,
            state: State::Waiting,
        });
        let begun = BegunPairingRequest {
            id: summary.id.clone(),
            code: format_code(&summary.code),
            seconds_left: whole_seconds(self.lifetime),
        };
        Ok((begun, summary))
    }

    /// The request `id`, if it still waits for an answer.
    pub fn waiting(&self, id: &str) -> Option<PendingPairingRequest> {
        let now = Instant::now();
        self.requests()
            .iter()
            .find(|request| {
                request.summary.id == id
                    && matches!(request.state, State::Waiting)
                    && request.expires > now
            })
            .map(|request| request.summary.clone())
    }

    /// Approves the request `id` with the pairing just made for it: its requester's next wait
    /// takes `token`. False if it no longer waits, when the caller revokes the pairing.
    pub fn approve(
        &self,
        id: &str,
        pairing: AgentPairingId,
        pairing_name: &str,
        token: Zeroizing<String>,
    ) -> bool {
        let now = Instant::now();
        let mut requests = self.requests();
        let Some(request) = requests.iter_mut().find(|request| {
            request.summary.id == id
                && matches!(request.state, State::Waiting)
                && request.expires > now
        }) else {
            return false;
        };
        request.state = State::Approved {
            token,
            pairing,
            pairing_name: pairing_name.to_owned(),
            until: now + self.lifetime,
        };
        drop(requests);
        self.changed.notify_all();
        true
    }

    /// Denies the request `id`; false if it no longer waits.
    pub fn deny(&self, id: &str) -> bool {
        let now = Instant::now();
        let mut requests = self.requests();
        let Some(request) = requests.iter_mut().find(|request| {
            request.summary.id == id
                && matches!(request.state, State::Waiting)
                && request.expires > now
        }) else {
            return false;
        };
        request.state = State::Denied {
            until: now + self.lifetime,
        };
        drop(requests);
        self.changed.notify_all();
        true
    }

    /// Waits up to `longest` (and never past [`LONGEST_WAIT`]) for the request `id` to be
    /// answered, for the requester holding `verifier`. Approved, the token is handed over now,
    /// and the request keeps only what an undo needs.
    pub fn wait(&self, id: &str, verifier: &str, longest: Duration) -> PairingRequestState {
        let started = Instant::now();
        let longest = longest.min(LONGEST_WAIT);
        let mut requests = self.requests();
        let Some(at) = requests
            .iter()
            .position(|request| request.summary.id == id && request.verified_by(verifier))
        else {
            return PairingRequestState::Gone;
        };
        // One wait at a time: a second is told the request is gone, and holds no thread.
        if requests[at].waited_on {
            return PairingRequestState::Gone;
        }
        requests[at].waited_on = true;
        loop {
            let now = Instant::now();
            // The vector may have changed while waiting: find the request again.
            let Some(request) = requests.iter_mut().find(|request| request.summary.id == id) else {
                return PairingRequestState::Gone;
            };
            // An expired request is left waiting for [`Self::sweep`], which tells the host so
            // that it dismisses and logs it.
            let answer = match &request.state {
                State::Waiting if request.expires <= now => Some(PairingRequestState::Expired),
                State::Waiting => {
                    let left = request.expires.saturating_duration_since(now);
                    let waited = now.duration_since(started);
                    if waited >= longest {
                        Some(PairingRequestState::Waiting {
                            seconds_left: whole_seconds(left),
                        })
                    } else {
                        None
                    }
                }
                State::Approved { .. } => {
                    let taken = std::mem::replace(&mut request.state, State::Denied { until: now });
                    let State::Approved {
                        token,
                        pairing,
                        pairing_name,
                        ..
                    } = taken
                    else {
                        unreachable!("matched above")
                    };
                    request.state = State::Taken {
                        pairing,
                        until: now + UNDO_LIFETIME,
                    };
                    Some(PairingRequestState::Approved {
                        token,
                        pairing: pairing_name,
                    })
                }
                State::Taken { .. } => Some(PairingRequestState::Gone),
                State::Denied { .. } => Some(PairingRequestState::Denied),
                State::Expired { .. } => Some(PairingRequestState::Expired),
            };
            if let Some(answer) = answer {
                request.waited_on = false;
                return answer;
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

    /// The pairing to revoke for the requester holding `verifier`, who took the token of the
    /// request `id` and couldn't use it. Only once, and only within [`UNDO_LIFETIME`].
    pub fn undo(
        &self,
        id: &str,
        verifier: &str,
    ) -> Option<(PendingPairingRequest, AgentPairingId)> {
        let now = Instant::now();
        let mut requests = self.requests();
        let at = requests.iter().position(|request| {
            request.summary.id == id
                && request.verified_by(verifier)
                && matches!(request.state, State::Taken { until, .. } if until > now)
        })?;
        let request = requests.remove(at);
        let State::Taken { pairing, .. } = request.state else {
            unreachable!("found Taken above")
        };
        Some((request.summary, pairing))
    }

    /// Marks the requests nobody answered in time as expired, takes back tokens nobody took in
    /// time, and forgets what nobody needs any longer.
    pub fn sweep(&self) -> Swept {
        let now = Instant::now();
        let mut swept = Swept::default();
        let mut requests = self.requests();
        for request in requests.iter_mut() {
            match &request.state {
                State::Waiting if request.expires <= now => {
                    request.state = State::Expired {
                        until: now + self.lifetime,
                    };
                    swept.expired.push(request.summary.clone());
                }
                State::Approved { until, .. } if *until <= now => {
                    let State::Approved { pairing, .. } = std::mem::replace(
                        &mut request.state,
                        State::Expired {
                            until: now + self.lifetime,
                        },
                    ) else {
                        unreachable!("matched above")
                    };
                    swept.untaken.push((request.summary.clone(), pairing));
                }
                _ => {}
            }
        }
        requests.retain(|request| request.kept(now));
        drop(requests);
        if !swept.expired.is_empty() {
            self.changed.notify_all();
        }
        swept
    }

    fn requests(&self) -> MutexGuard<'_, Vec<Request>> {
        self.requests
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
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

/// The ids of the tools a request may name.
fn tool_ids() -> String {
    Tool::ALL
        .into_iter()
        .filter(|tool| tool.reaches_headless_host())
        .map(Tool::id)
        .collect::<Vec<_>>()
        .join(", ")
}

/// A SHA-256 in URL-safe base64 without padding: 43 characters.
fn is_challenge(challenge: &str) -> bool {
    challenge.len() == 43
        && challenge
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// A requested name as it may be shown: on one line, cut to [`MAX_NAME_CHARS`], without `/`,
/// which would make a path of its subgroup; `None` when nothing is left.
fn shown_name(name: &str) -> Option<String> {
    let shown: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| if c == '/' { '-' } else { c })
        .take(MAX_NAME_CHARS)
        .collect();
    let shown = shown.trim().to_owned();
    (!shown.is_empty()).then_some(shown)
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
        if requests.iter().all(|request| request.summary.code != code) {
            return code;
        }
    }
}

/// Rounded up: a request just made has the whole timeout.
fn whole_seconds(left: Duration) -> u32 {
    u32::try_from(left.as_secs() + u64::from(left.subsec_nanos() > 0)).unwrap_or(u32::MAX)
}
