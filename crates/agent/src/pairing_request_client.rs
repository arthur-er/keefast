//! The requester's side of a pairing request (ADR 0016 "Narrow by default"): what
//! `keefast-agent connect <tool> --host …` runs on a machine without keefast, and what the
//! desktop app runs to connect a tool to a Headless host it is an Approver for.
//!
//! [`connect_tool`] is the whole of it, in this order, so that an approval is never wasted and
//! nothing is written unless everything worked:
//!
//! 1. The tool's config is checked: the tool can reach a Headless host, and its config can be
//!    read and changed as Connect changes it. Nothing has been asked yet.
//! 2. The host is asked for a pairing, with the SHA-256 of a verifier made here and never shown;
//!    it answers with a code, which is shown to the user to type into an Approver, which is never
//!    told it.
//! 3. It waits for the answer: approved, a token; denied, or expired at the Approver timeout,
//!    nothing.
//! 4. The tool's config is written through the Connect module, then the host is told so, and
//!    only then makes the pairing with that token. If the config can't be written, nothing is
//!    confirmed and nothing was made. If the host refuses the confirmation, the token opens
//!    nothing, and the `keefast` server the config held before is put back, or none. If no answer
//!    is keefast's own, as when a proxy fails, whether the pairing was made isn't known: the config
//!    is left as written, and the user is told how to check on the host.
//!
//! The token the config held before never leaves the machine: it may be another host's, or a
//! Vault's here. The confirmation names it only by its SHA-256, as a Vault keeps it.
//!
//! It uses plain blocking HTTP (`ureq`), as `keefast-agent run` does, over HTTPS with the public
//! roots or the host's own CA, and follows no redirect: the token comes back only from the
//! address given.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::Deserialize;
use zeroize::Zeroizing;

use crate::connect::{self, ConnectError, Connected, Home, Target, Tool};
use crate::pairing_request::{
    BegunPairingRequest, ConfirmedPairing, LONGEST_WAIT, PAIRING_REQUESTS_PATH,
    PairingConfirmation, PairingRequestAsk, PairingRequestState, challenge_of, new_verifier,
};

/// A Headless host, as a requester reaches it.
#[derive(Debug, Clone)]
pub struct RemoteHost {
    /// Its address: the one Agents use, with or without `/mcp`.
    pub url: String,
    /// The PEM of its own certificate or its CA, trusted instead of the public roots.
    pub certificate: Option<String>,
}

impl RemoteHost {
    /// The host at `url`, which must be HTTPS unless it is on this machine: the token comes back
    /// over it.
    pub fn at(url: &str) -> Result<Self, String> {
        let url = url.trim().trim_end_matches('/');
        let parsed = url::Url::parse(url)
            .map_err(|error| format!("{url} isn't an address keefast can use: {error}"))?;
        let loopback = match parsed.host() {
            Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            Some(url::Host::Ipv4(address)) => address.is_loopback(),
            Some(url::Host::Ipv6(address)) => address.is_loopback(),
            None => false,
        };
        match parsed.scheme() {
            "https" => {}
            "http" if loopback => {}
            "http" => {
                return Err(format!(
                    "{url} isn't HTTPS: keefast asks a Headless host on another machine for a \
                     token only over HTTPS"
                ));
            }
            scheme => {
                return Err(format!(
                    "{url}: keefast reaches a Headless host over HTTPS, not {scheme}"
                ));
            }
        }
        Ok(Self {
            url: url.to_owned(),
            certificate: None,
        })
    }

    /// Trusts the certificate, or CA certificate, in `pem` for the host instead of the public
    /// roots.
    pub fn trusting(mut self, pem: &str) -> Result<Self, String> {
        crate::trust::certificates(pem)?;
        self.certificate = Some(pem.to_owned());
        Ok(self)
    }

    /// The host's address, without `/mcp` or a trailing `/`.
    fn base(&self) -> &str {
        let base = self.url.trim_end_matches('/');
        base.strip_suffix("/mcp").unwrap_or(base)
    }

    fn agent(&self, global: Duration) -> ureq::Agent {
        ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                // A redirect could send the verifier, and the token, elsewhere.
                .max_redirects(0)
                .https_only(self.base().starts_with("https://"))
                .tls_config(crate::trust::tls(self.certificate.as_deref()))
                .timeout_connect(Some(Duration::from_secs(15)))
                .timeout_global(Some(global))
                .build(),
        )
    }

    /// POSTs `body`, JSON: the status and the answer's text, or why it couldn't.
    fn post(
        &self,
        path: &str,
        body: &str,
        global: Duration,
    ) -> Result<(u16, Zeroizing<String>), String> {
        let url = format!("{}{path}", self.base());
        let mut response = self
            .agent(global)
            .post(&url)
            .header("Content-Type", "application/json")
            .send(body)
            .map_err(|error| format!("can't reach keefast at {}: {error}", self.base()))?;
        let status = response.status().as_u16();
        if (300..400).contains(&status) {
            return Err(format!(
                "keefast at {} answered with a redirect, which keefast-agent doesn't follow: give \
                 the address it leads to",
                self.base()
            ));
        }
        let text = response
            .body_mut()
            .with_config()
            .limit(1 << 20)
            .read_to_string()
            .map_err(|error| format!("keefast's answer couldn't be read: {error}"))?;
        Ok((status, Zeroizing::new(text)))
    }
}

/// Why the host refused a request at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No Approver was online to ask.
    NoApprover,
    /// The Vault on the host is locked.
    Locked,
    /// Too many requests wait already.
    TooMany,
    /// It couldn't be read, or named a tool the host refuses.
    Bad,
    /// The host takes no pairing requests: turned off, or from before them.
    NotTaken,
    /// Something else.
    Other,
}

/// Why a pairing request got no token.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    #[error("{message}")]
    Refused { refusal: Refusal, message: String },
    #[error(
        "the pairing request was denied on the Approver, or its code was typed wrong too many times"
    )]
    Denied,
    #[error("nobody approved the pairing request in time")]
    Expired,
    #[error(
        "keefast lost track of the pairing request: it may have been answered already, or have \
         expired"
    )]
    Gone,
    #[error("{0}")]
    Unreachable(String),
}

/// A pairing request asked: the code to show, and how to wait for its answer. Only this holds
/// its verifier.
pub struct PairingRequest {
    host: RemoteHost,
    pub id: String,
    /// The code to show, for the user to type into an Approver, which is never told it:
    /// `ABCD-EFGH`.
    pub code: String,
    /// How long the Approvers have to answer.
    pub seconds_left: u32,
    verifier: Zeroizing<String>,
}

/// An approved request: the new Agent pairing's name and token. Its `Debug` never shows the
/// token.
pub struct Approved {
    pub pairing: String,
    pub token: Zeroizing<String>,
}

impl std::fmt::Debug for Approved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Approved")
            .field("pairing", &self.pairing)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct Refused {
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
}

/// Asks `host` for an Agent pairing for `tool`, called `name` unless the Approver says
/// otherwise; an empty name is the tool's.
pub fn request_pairing(
    host: &RemoteHost,
    tool: Tool,
    name: &str,
) -> Result<PairingRequest, RequestError> {
    let verifier = new_verifier();
    let ask = PairingRequestAsk {
        tool: tool.id().to_owned(),
        name: name.trim().to_owned(),
        challenge: challenge_of(&verifier),
    };
    let body = serde_json::to_string(&ask).expect("a request is plain JSON");
    let (status, text) = host
        .post(PAIRING_REQUESTS_PATH, &body, Duration::from_secs(30))
        .map_err(RequestError::Unreachable)?;
    if status == 201 {
        let begun: BegunPairingRequest = serde_json::from_str(&text).map_err(|error| {
            RequestError::Unreachable(format!("keefast's answer couldn't be read: {error}"))
        })?;
        return Ok(PairingRequest {
            host: host.clone(),
            id: begun.id,
            code: begun.code,
            seconds_left: begun.seconds_left,
            verifier,
        });
    }
    let refused = serde_json::from_str::<Refused>(&text).ok();
    let refusal = match refused.as_ref().map(|refused| refused.error.as_str()) {
        Some("no_approver") => Refusal::NoApprover,
        Some("locked") => Refusal::Locked,
        Some("too_many") => Refusal::TooMany,
        Some("bad_request") => Refusal::Bad,
        _ => Refusal::Other,
    };
    let message = match refused {
        Some(refused) if !refused.message.is_empty() => refused.message,
        _ if status == 404 || status == 405 => {
            return Err(RequestError::Refused {
                refusal: Refusal::NotTaken,
                message: format!(
                    "{} doesn't take pairing requests: its keefast-agent was started with \
                     --no-pairing-requests, or is too old for them. Make a pairing there with \
                     `keefast-agent pairing add` instead",
                    host.base()
                ),
            });
        }
        _ => format!("keefast at {} answered {status}", host.base()),
    };
    Err(RequestError::Refused { refusal, message })
}

impl PairingRequest {
    /// Waits for the Approvers' answer until the request expires: the token once approved.
    pub fn wait(&self) -> Result<Approved, RequestError> {
        // A little past the host's own deadline, so the host says it expired, not this.
        let deadline = Instant::now() + Duration::from_secs(u64::from(self.seconds_left) + 15);
        let body =
            Zeroizing::new(serde_json::json!({ "verifier": self.verifier.as_str() }).to_string());
        let path = format!("{PAIRING_REQUESTS_PATH}/{}/wait", self.id);
        let mut lost: Option<String> = None;
        while Instant::now() < deadline {
            let answered = self
                .host
                .post(&path, &body, LONGEST_WAIT + Duration::from_secs(20));
            let (status, text) = match answered {
                Ok(answered) => answered,
                Err(why) => {
                    // The network may have dropped the answer: ask again, the token included,
                    // until the request's time is up.
                    lost = Some(why);
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
            };
            let state = serde_json::from_str::<PairingRequestState>(&text);
            match (status, state) {
                (_, Ok(PairingRequestState::Waiting { .. })) => {}
                (_, Ok(PairingRequestState::Approved { token, pairing })) => {
                    return Ok(Approved { pairing, token });
                }
                (_, Ok(PairingRequestState::Denied)) => return Err(RequestError::Denied),
                (_, Ok(PairingRequestState::Expired)) => return Err(RequestError::Expired),
                (_, Ok(PairingRequestState::Gone)) | (404, _) => {
                    if let Some(why) = lost {
                        // An answer lost on the way may have carried the token. Unconfirmed, it
                        // opens nothing: the host makes no pairing for it.
                        return Err(RequestError::Unreachable(format!(
                            "the connection to keefast dropped while waiting ({why}), and its \
                             answer was lost; nothing was paired: connect again"
                        )));
                    }
                    return Err(RequestError::Gone);
                }
                (status, Err(_)) => {
                    return Err(RequestError::Unreachable(format!(
                        "keefast at {} answered {status}",
                        self.host.base()
                    )));
                }
            }
        }
        Err(match lost {
            Some(why) => RequestError::Unreachable(why),
            None => RequestError::Expired,
        })
    }

    /// Tells the host the tool's config now holds `approved`'s token, so that it makes the
    /// pairing. `replaced` is the token the config held before, if any: only its
    /// [`crate::token_hash`] is sent, for the host to name the pairing it belongs to if it is one
    /// of its own.
    ///
    /// Only keefast's own refusal (`{"error": …}`) is taken as one. Anything else, as a proxy's
    /// 502 or a dropped connection, says nothing of whether the pairing was made: the
    /// confirmation is asked again, which is safe, a few times.
    pub fn confirm(
        &self,
        approved: &Approved,
        replaced: Option<&str>,
    ) -> Result<ConfirmedPairing, ConfirmError> {
        let confirmation = PairingConfirmation {
            verifier: self.verifier.clone(),
            token: approved.token.clone(),
            replaced_hash: replaced.map(crate::token_hash),
        };
        let body = Zeroizing::new(
            serde_json::to_string(&confirmation).expect("a confirmation is plain JSON"),
        );
        let path = format!("{PAIRING_REQUESTS_PATH}/{}/confirm", self.id);
        let mut last = String::new();
        for attempt in 0..CONFIRM_ATTEMPTS {
            if attempt > 0 {
                std::thread::sleep(Duration::from_secs(2));
            }
            match self.host.post(&path, &body, Duration::from_secs(30)) {
                Ok((200, text)) => match serde_json::from_str(&text) {
                    Ok(done) => return Ok(done),
                    Err(error) => last = format!("keefast's answer couldn't be read: {error}"),
                },
                // Another confirmation of this request is making it: ask again.
                Ok((409, _)) => last = "keefast was still making the pairing".to_owned(),
                Ok((status, text)) => match serde_json::from_str::<Refused>(&text) {
                    Ok(refused) if !refused.error.is_empty() => {
                        return Err(ConfirmError::Refused(if refused.message.is_empty() {
                            format!("keefast at {} answered {status}", self.host.base())
                        } else {
                            refused.message
                        }));
                    }
                    _ => {
                        last = format!(
                            "{} answered {status}, which isn't keefast's own answer",
                            self.host.base()
                        );
                    }
                },
                Err(why) => last = why,
            }
        }
        Err(ConfirmError::Unknown(last))
    }
}

/// How many times a confirmation is asked before its outcome is left unknown.
const CONFIRM_ATTEMPTS: usize = 4;

/// Why a confirmation made no pairing, as far as the requester can tell.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfirmError {
    /// The host answered, and made no pairing.
    #[error("{0}")]
    Refused(String),
    /// The host couldn't be reached, so whether it made the pairing isn't known.
    #[error("{0}")]
    Unknown(String),
}

/// What [`connect_tool`] did.
#[derive(Debug)]
pub struct RemoteConnected {
    /// The Agent pairing made on the host, by its name.
    pub pairing: String,
    /// The Agent pairing of the host whose token the config held before, by its name: it still
    /// exists, and its token is now only in the config's backup.
    pub replaced: Option<String>,
    pub connected: Connected,
}

/// What became of the tool's config when the host refused a confirmation: the token in it
/// opens nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutBack {
    /// The `keefast` server it held before is back, as it was.
    Restored,
    /// It held none: the `keefast` server is out of it again.
    Removed,
    /// Neither could be done: why, and the backup of the config as it was, if there is one.
    Failed {
        why: String,
        backup: Option<PathBuf>,
    },
}

/// Why [`connect_tool`] connected nothing.
#[derive(Debug, thiserror::Error)]
pub enum RemoteConnectError {
    /// The tool can't reach a Headless host, or its config can't be changed: nothing was asked.
    #[error(transparent)]
    Config(ConnectError),
    #[error(transparent)]
    Request(RequestError),
    /// Approved, but the config couldn't be written: nothing was confirmed, so the host made no
    /// pairing.
    #[error("{0}")]
    Write(ConnectError),
    /// The config was written, but the host refused the confirmation and made no pairing; what
    /// the config held before was put back, if it could be.
    #[error("{}", unconfirmed_text(error, put_back, tool))]
    Unconfirmed {
        error: String,
        put_back: PutBack,
        tool: Tool,
    },
    /// The config was written, but the host's answer to the confirmation was never keefast's,
    /// so whether it made the pairing isn't known. The config is left as written.
    #[error("{}", unknown_text(why, host, pairing, config))]
    Unknown {
        why: String,
        /// The host's address.
        host: String,
        /// The pairing the host makes if it took the confirmation, by the name approved.
        pairing: String,
        config: PathBuf,
    },
}

fn unconfirmed_text(error: &str, put_back: &PutBack, tool: &Tool) -> String {
    let error = error.trim_end_matches('.');
    let tool = tool.name();
    let after = match put_back {
        PutBack::Restored => format!(
            "keefast put back the keefast server {tool}'s config held before, so it reaches what \
             it reached before."
        ),
        PutBack::Removed => {
            format!("keefast took its keefast server back out of {tool}'s config.")
        }
        PutBack::Failed { why, backup } => {
            let backup = match backup {
                Some(backup) => format!(" {tool}'s config as it was is in {}.", backup.display()),
                None => String::new(),
            };
            format!(
                "keefast couldn't put {tool}'s config back as it was ({why}): its keefast server \
                 holds a token that opens nothing.{backup}"
            )
        }
    };
    format!("The host made no pairing: {error}. {after}")
}

fn unknown_text(why: &str, host: &str, pairing: &str, config: &std::path::Path) -> String {
    format!(
        "keefast wrote {}, but {host} never gave keefast's answer to the confirmation ({why}), so \
         the pairing may or may not exist. On the host, `keefast-agent pairing list` shows it if it \
         does, as “{pairing}” or a name like it; if it is there and you don't want it, \
         `keefast-agent pairing revoke \"{pairing}\"`. If it isn't, the token in the config opens \
         nothing: connect again.",
        config.display()
    )
}

/// Connects `tool`, under `home`, to the Headless host `host` (whose CA, if it has its own, is
/// the file `ca`): checks its config, asks the host for a pairing called `name`, tells
/// `show_code` the code to show while the Approvers decide, and writes the config with the
/// token once approved. See the module's notes for what each failure leaves.
pub fn connect_tool(
    home: &Home,
    tool: Tool,
    host: &RemoteHost,
    ca: Option<PathBuf>,
    name: &str,
    show_code: &mut dyn FnMut(&PairingRequest),
) -> Result<RemoteConnected, RemoteConnectError> {
    let target = Target::HeadlessHost {
        url: host.url.clone(),
        ca,
    };
    connect::check(home, tool, &target).map_err(RemoteConnectError::Config)?;
    let request = request_pairing(host, tool, name).map_err(RemoteConnectError::Request)?;
    show_code(&request);
    let approved = request.wait().map_err(RemoteConnectError::Request)?;
    write_and_confirm(home, tool, &target, &request, &approved)
}

/// Writes `tool`'s config under `home` with `approved`'s token, reaching `target`, then confirms
/// `request` to the host, which only then makes the pairing. A config that can't be written is
/// never confirmed. A confirmation the host refuses puts back what the config held before.
pub fn write_and_confirm(
    home: &Home,
    tool: Tool,
    target: &Target,
    request: &PairingRequest,
    approved: &Approved,
) -> Result<RemoteConnected, RemoteConnectError> {
    let connected =
        connect::connect(home, tool, target, &approved.token).map_err(RemoteConnectError::Write)?;
    let replaced = match &connected.replaced {
        connect::Replaced::Token(token) => Some(token.as_str()),
        _ => None,
    };
    match request.confirm(approved, replaced) {
        Ok(done) => Ok(RemoteConnected {
            pairing: done.pairing,
            replaced: done.replaced,
            connected,
        }),
        Err(ConfirmError::Refused(error)) => {
            let put = connect::put_back(home, tool, &connected, &approved.token);
            let backup = || {
                let name = connected
                    .config
                    .file_name()
                    .map(|name| name.to_string_lossy());
                connected
                    .backups
                    .iter()
                    .find(|backup| {
                        let backup = backup.file_name().map(|name| name.to_string_lossy());
                        matches!((&name, backup), (Some(name), Some(backup)) if backup.starts_with(name.as_ref()))
                    })
                    .cloned()
            };
            let put_back = match put.config {
                connect::Removal::Removed { .. } => match connected.replaced {
                    connect::Replaced::Nothing => PutBack::Removed,
                    _ => PutBack::Restored,
                },
                connect::Removal::NotThere { .. }
                    if matches!(connected.replaced, connect::Replaced::Nothing) =>
                {
                    PutBack::Removed
                }
                connect::Removal::NotThere { file } => PutBack::Failed {
                    why: format!("{} has no keefast server any more", file.display()),
                    backup: backup(),
                },
                connect::Removal::Elsewhere { file } => PutBack::Failed {
                    why: format!("{} was changed meanwhile", file.display()),
                    backup: backup(),
                },
                connect::Removal::Failed(error) => PutBack::Failed {
                    why: error.to_string(),
                    backup: backup(),
                },
            };
            Err(RemoteConnectError::Unconfirmed {
                error,
                put_back,
                tool,
            })
        }
        Err(ConfirmError::Unknown(why)) => Err(RemoteConnectError::Unknown {
            why,
            host: request.host.base().to_owned(),
            pairing: approved.pairing.clone(),
            config: connected.config.clone(),
        }),
    }
}
