//! Connect an AI tool on this machine to a Headless host this desktop is an Approver for (ADR
//! 0016 "Narrow by default"; ticket #225): the same pairing request `keefast-agent connect`
//! makes, approved here in the app, like on any Approver.
//!
//! - **The host makes the pairing, not this desktop, and only once the config holds it.** The
//!   desktop asks the host for one and shows the code; the host offers the request to its
//!   Approvers, without the code, this desktop among them, which answer the three Connect
//!   questions. Approving it here sends the code this desktop holds; on another Approver, the user
//!   types the code shown. Approved, the
//!   host hands the token over once; the desktop writes the config, then confirms, and only then
//!   does the host make the pairing. A config that couldn't be written, a request given up on,
//!   or a confirmation refused leaves nothing in the host's Vault.
//! - **The config is checked before asking.** What it holds already is said before connecting,
//!   as Connect to a Vault here says it; once connected, the Agent pairing of an unlocked Vault
//!   here whose token it held is revoked, and a Gateway pairing's is left.
//! - **Only this desktop holds the request's verifier,** in memory, until the request is
//!   answered. A request given up on (`cancel`) is denied if this desktop can still answer it;
//!   approved after, its token is neither written nor confirmed.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use keefast_agent::connect::{self, Home, Replaced, Target};
use keefast_agent::pairing_request::PairingRequestAnswer;
use keefast_agent::pairing_request_client::{
    Refusal, RemoteConnectError, RequestError, request_pairing, write_and_confirm,
};
use serde::Serialize;
use specta::Type;

use super::Core;
use super::connect::{AiTool, connect_error, home, revoke_replaced, shell_outcome};
use crate::agent_hosts::{self, Requested};
use crate::core::AppCore;
use crate::error::{ApiError, ApiResult, ErrorKind, log_unshown};

/// This module's commands, as `specta_builder()` registers them for the web UI through
/// `collect_all_commands!`: a new command is listed here.
macro_rules! commands {
    ($($chain:tt)*) => {
        crate::commands::collect_all_commands!(@listed [
            request_ai_tool_pairing,
            finish_ai_tool_pairing,
            cancel_ai_tool_pairing,
        ] $($chain)*)
    };
}
pub(crate) use commands;

/// A pairing request asked of a host: the code to type into another Approver of it, as this
/// desktop's own Approver dialog sends it itself.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RequestedAiToolPairing {
    /// The request, for `finish_ai_tool_pairing` and `cancel_ai_tool_pairing`.
    pub request: String,
    pub host_name: String,
    /// The code the host gave the request, as people read it: `ABCD-EFGH`. No Approver is told
    /// it.
    pub code: String,
    /// How many seconds the Approvers have to answer.
    pub seconds_left: u32,
}

/// A tool just connected to a Headless host.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedRemoteAiTool {
    /// The Agent pairing the host made, by its name.
    pub pairing_name: String,
    pub host_name: String,
    /// The config written.
    pub config_path: String,
    /// Where the config's link leads, when it is one: the file the token was written to.
    pub link_target: Option<String>,
    /// The backups of the files keefast changed, as they were before.
    pub backups: Vec<String>,
    /// The file its shell gets the token from, if it does.
    pub shell_file: Option<String>,
    /// What the user should know: the pairing it replaced, why its shell doesn't get the token,
    /// what the tool itself must do.
    pub notes: Vec<String>,
}

fn request_error(error: RequestError) -> ApiError {
    let message = |text: &str| format!("{}.", upper_first(text));
    match error {
        RequestError::Refused {
            refusal,
            message: text,
        } => {
            let kind = match refusal {
                Refusal::NoApprover | Refusal::Locked | Refusal::NotTaken | Refusal::Other => {
                    ErrorKind::Unavailable
                }
                Refusal::TooMany => ErrorKind::Conflict,
                Refusal::Bad => ErrorKind::Invalid,
            };
            ApiError::new(kind, message(&text))
        }
        RequestError::Denied => ApiError::new(
            ErrorKind::Cancelled,
            "The pairing request was denied on the Approver, or its code was typed wrong too many \
             times. Nothing was written.",
        ),
        RequestError::Expired => ApiError::new(
            ErrorKind::Cancelled,
            "Nobody approved the pairing request in time. Nothing was written.",
        ),
        RequestError::Gone => ApiError::new(
            ErrorKind::NotFound,
            "The host lost track of the pairing request. Nothing was written: connect again.",
        ),
        RequestError::Unreachable(why) => {
            agent_hosts::log_unreachable(&why);
            ApiError::new(
                ErrorKind::Unavailable,
                "The Agent host couldn't be reached. Nothing was written.",
            )
        }
    }
}

fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Asks the Agent host `host` for an Agent pairing for `tool`, called `name` (the tool's name
/// if empty), once its config under `home` is checked: it can reach a Headless host, and can be
/// read and changed. The request waits, with this desktop's other Approver requests, until one
/// of the host's Approvers answers it.
pub fn request(
    core: &AppCore,
    home: &Home,
    host: &str,
    tool: AiTool,
    name: &str,
) -> ApiResult<RequestedAiToolPairing> {
    let Some(tool) = tool.tool().filter(|tool| tool.reaches_headless_host()) else {
        return Err(ApiError::invalid(
            "That tool can't reach an Agent host on another machine: connect it to a Vault on \
             this computer instead.",
        ));
    };
    let (host_name, remote, ca) = core.agent_hosts().remote(host)?;
    let target = Target::HeadlessHost {
        url: remote.url.clone(),
        ca: ca.clone(),
    };
    connect::check(home, tool, &target).map_err(connect_error)?;
    let request = request_pairing(&remote, tool, name).map_err(request_error)?;
    let begun = RequestedAiToolPairing {
        request: request.id.clone(),
        host_name: host_name.clone(),
        code: request.code.clone(),
        seconds_left: request.seconds_left,
    };
    core.agent_hosts().keep_requested(Requested {
        tool,
        host: host.to_owned(),
        host_name,
        target,
        cancelled: Arc::new(AtomicBool::new(false)),
        request: Arc::new(request),
        asked: Instant::now(),
    });
    // The host offers the request to its Approvers before it answers here, so the UI may have
    // read it as a stranger's: tell it to read again.
    core.agent_hosts_changed(false);
    Ok(begun)
}

/// Waits for the answer to the pairing request `id` and, once approved, writes the tool's config
/// under `home` with the token, then confirms it to the host, which makes the pairing. It blocks
/// until the request is answered or expires.
pub fn finish(core: &Arc<AppCore>, home: &Home, id: &str) -> ApiResult<ConnectedRemoteAiTool> {
    let over = || {
        ApiError::new(
            ErrorKind::NotFound,
            "That pairing request is over: connect again.",
        )
    };
    let (tool, host_name, target, cancelled, request) = {
        let hosts = core.agent_hosts();
        let requested = hosts.requested(id).ok_or_else(over)?;
        (
            requested.tool,
            requested.host_name.clone(),
            requested.target.clone(),
            Arc::clone(&requested.cancelled),
            Arc::clone(&requested.request),
        )
    };
    let waited = request.wait();
    core.agent_hosts().forget_requested(id);
    let approved = waited.map_err(request_error)?;
    if cancelled.load(Ordering::SeqCst) {
        return Err(ApiError::new(
            ErrorKind::Cancelled,
            "Connecting was stopped. Nothing was written, and the host made no pairing.",
        ));
    }
    let done = match write_and_confirm(home, tool, &target, &request, &approved) {
        Ok(done) => done,
        Err(RemoteConnectError::Write(error)) => {
            let failed = connect_error(error);
            return Err(ApiError::new(
                failed.kind,
                format!(
                    "{} The host makes the pairing only once the config holds its token, so it \
                     made none.",
                    failed.message
                ),
            ));
        }
        Err(error @ RemoteConnectError::Unconfirmed { .. }) => {
            return Err(ApiError::new(
                ErrorKind::Unavailable,
                format!("{host_name}: {error}"),
            ));
        }
        Err(RemoteConnectError::Unknown {
            why,
            host,
            pairing,
            config,
        }) => {
            // Why may be the HTTP client's account, which goes to stderr, not to the UI.
            log_unshown(format_args!(
                "{host} never gave keefast's answer to the confirmation: {why}"
            ));
            let shown = RemoteConnectError::Unknown {
                why: "keefast wrote why to its error output".to_owned(),
                host,
                pairing,
                config,
            };
            return Err(ApiError::new(ErrorKind::Unavailable, shown.to_string()));
        }
        Err(RemoteConnectError::Config(error)) => return Err(connect_error(error)),
        Err(RemoteConnectError::Request(error)) => return Err(request_error(error)),
    };
    let connected = done.connected;
    let mut notes = Vec::new();
    match (&connected.replaced, &done.replaced) {
        (Replaced::Token(_), Some(old)) => notes.push(format!(
            "Its config held the token of the Agent pairing “{old}” on {host_name}, which is \
             still there beside “{}”: revoke it on the host if nothing else uses it.",
            done.pairing
        )),
        (replaced, _) => {
            notes.extend(revoke_replaced(core, replaced, ""));
            core.autosave();
        }
    }
    let shell_file = shell_outcome(&connected.shell, &mut notes);
    notes.extend(connected.notes.iter().cloned());
    Ok(ConnectedRemoteAiTool {
        pairing_name: done.pairing,
        host_name,
        config_path: connected.config.display().to_string(),
        link_target: (connected.written != connected.config)
            .then(|| connected.written.display().to_string()),
        backups: connected
            .backups
            .iter()
            .map(|backup| backup.display().to_string())
            .collect(),
        shell_file,
        notes,
    })
}

/// Gives up on the pairing request `id`: denies it if this desktop can still answer it, and
/// whatever is approved after is neither written nor confirmed, so the host makes no pairing.
pub fn cancel(core: &AppCore, id: &str) {
    let host = {
        let hosts = core.agent_hosts();
        let Some(requested) = hosts.requested(id) else {
            return;
        };
        requested.cancelled.store(true, Ordering::SeqCst);
        requested.host.clone()
    };
    let deny = PairingRequestAnswer {
        approve: false,
        ..PairingRequestAnswer::default()
    };
    // Best effort: another Approver may have answered it, or it may not be offered here.
    let _ = agent_hosts::answer_agent_pairing_request(core, &host, id, &deny);
}

/// Asks the Agent host `host` for an Agent pairing for `tool` on this machine, called `name`
/// (the tool's name if empty), and gives the code to type into another Approver of the host.
/// Its tool's config is checked first; nothing is written until `finish_ai_tool_pairing`.
#[tauri::command]
#[specta::specta]
pub async fn request_ai_tool_pairing(
    core: Core<'_>,
    host: String,
    tool: AiTool,
    name: String,
) -> ApiResult<RequestedAiToolPairing> {
    let home = home()?;
    let core = Arc::clone(&core);
    super::blocking(move || request(&core, &home, &host, tool, &name)).await?
}

/// Waits for an Approver to answer the pairing request `request`, and writes the tool's config
/// once it is approved. Denied, expired, or the host gone: nothing is written.
#[tauri::command]
#[specta::specta]
pub async fn finish_ai_tool_pairing(
    core: Core<'_>,
    request: String,
) -> ApiResult<ConnectedRemoteAiTool> {
    let home = home()?;
    let core = Arc::clone(&core);
    super::blocking(move || finish(&core, &home, &request)).await?
}

/// Gives up on the pairing request `request`: it is denied if this desktop can still answer
/// it, and nothing is written.
#[tauri::command]
#[specta::specta]
pub async fn cancel_ai_tool_pairing(core: Core<'_>, request: String) -> ApiResult<()> {
    let core = Arc::clone(&core);
    super::blocking(move || cancel(&core, &request)).await
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::path::Path;
    use std::sync::Mutex;

    use keefast_agent::approver_client::ApproverClientEvent;
    use keefast_agent::connect::Tool;
    use keefast_agent::pairing_request::PairingRequestPrompt;
    use keefast_agent::{AgentSettingsExt, StandingApprovalsExt};
    use keefast_workspace::{UnlockSecrets, VaultLocation};

    use super::*;
    use crate::core::tests::core;

    /// A Headless host on this machine that answers a wait with `wait` and the confirmations with
    /// `confirms` in turn, the last again after that, and keeps the paths asked of it and the
    /// bodies sent.
    struct FakeHost {
        url: String,
        asked: Arc<Mutex<Vec<String>>>,
        bodies: Arc<Mutex<Vec<String>>>,
    }

    const CONFIRMED: (&str, &str) = ("200 OK", r#"{"pairing":"Cursor"}"#);
    const PROXY_ERROR: (&str, &str) = ("502 Bad Gateway", "<html>502 Bad Gateway</html>");
    const LOCKED: (&str, &str) = (
        "503 Service Unavailable",
        r#"{"error":"locked","message":"the Vault is locked, and Agent pairings are kept in it: unlock it first"}"#,
    );

    impl FakeHost {
        fn answering(wait: &'static str) -> Self {
            Self::confirming(wait, CONFIRMED)
        }

        fn confirming(wait: &'static str, confirm: (&'static str, &'static str)) -> Self {
            Self::confirming_in_turn(wait, &[confirm])
        }

        fn confirming_in_turn(
            wait: &'static str,
            confirms: &[(&'static str, &'static str)],
        ) -> Self {
            Self::start(wait, confirms, "ABCD-EFGH")
        }

        /// As [`Self::answering`] an approval, giving the request it is asked for `code`.
        fn issuing(code: &'static str) -> Self {
            Self::start(APPROVED, &[CONFIRMED], code)
        }

        fn start(
            wait: &'static str,
            confirms: &[(&'static str, &'static str)],
            code: &'static str,
        ) -> Self {
            let confirms = confirms.to_vec();
            let begun = format!(r#"{{"id":"r1","code":"{code}","seconds_left":60}}"#);
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let asked = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&asked);
            let bodies = Arc::new(Mutex::new(Vec::new()));
            let sent = Arc::clone(&bodies);
            std::thread::spawn(move || {
                let mut confirmed = 0;
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { return };
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
                    let mut length = 0;
                    loop {
                        let mut header = String::new();
                        reader.read_line(&mut header).unwrap();
                        if header.trim().is_empty() {
                            break;
                        }
                        if let Some((name, value)) = header.split_once(':')
                            && name.eq_ignore_ascii_case("content-length")
                        {
                            length = value.trim().parse().unwrap();
                        }
                    }
                    let mut body = vec![0; length];
                    reader.read_exact(&mut body).unwrap();
                    let (status, answer) = match path.as_str() {
                        "/connect/requests" => ("201 Created", begun.as_str()),
                        "/connect/requests/r1/wait" => ("200 OK", wait),
                        // An Approver's answers: taken, the code wrong, the code wrong once too
                        // often.
                        "/approver/pairing-requests/r1" => ("204 No Content", ""),
                        "/approver/pairing-requests/wrong" => (
                            "422 Unprocessable Entity",
                            r#"{"error":"wrong_code","message":"that isn't the code keefast-agent connect printed: type the code it printed"}"#,
                        ),
                        "/approver/pairing-requests/denied" => (
                            "409 Conflict",
                            r#"{"error":"denied","message":"the code was typed wrong too many times, so keefast denied the request: run keefast-agent connect again"}"#,
                        ),
                        "/connect/requests/r1/confirm" => {
                            confirmed += 1;
                            confirms[(confirmed - 1).min(confirms.len() - 1)]
                        }
                        _ => ("404 Not Found", ""),
                    };
                    log.lock().unwrap().push(path);
                    sent.lock()
                        .unwrap()
                        .push(String::from_utf8_lossy(&body).into_owned());
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                }
            });
            Self { url, asked, bodies }
        }

        fn confirmations(&self) -> usize {
            self.asked()
                .iter()
                .filter(|path| *path == "/connect/requests/r1/confirm")
                .count()
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }

        /// The answers sent for the pairing request `id`, as JSON.
        fn answers(&self, id: &str) -> Vec<serde_json::Value> {
            let path = format!("/approver/pairing-requests/{id}");
            let asked = self.asked();
            let bodies = self.bodies.lock().unwrap().clone();
            asked
                .iter()
                .zip(bodies)
                .filter(|(asked, _)| **asked == path)
                .map(|(_, body)| serde_json::from_str(&body).unwrap())
                .collect()
        }

        fn confirmed(&self) -> bool {
            self.asked()
                .iter()
                .any(|path| path == "/connect/requests/r1/confirm")
        }
    }

    const APPROVED: &str = r#"{"state":"approved","token":"kfa_test-token","pairing":"Cursor"}"#;

    fn added(core: &Arc<AppCore>, url: &str) -> String {
        agent_hosts::add(core, "build server", url, "kfapprover_test-token", None)
            .unwrap()
            .id
    }

    fn keefast_token(home: &Home) -> Option<String> {
        let text = std::fs::read_to_string(Tool::Cursor.config_path(home)).ok()?;
        let config: serde_json::Value = serde_json::from_str(&text).unwrap();
        let header = config["mcpServers"]["keefast"]["headers"]["Authorization"].as_str()?;
        Some(header.trim_start_matches("Bearer ").to_owned())
    }

    #[test]
    fn connecting_a_tool_to_a_host_writes_its_config_once_approved_then_confirms_it() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        assert_eq!(
            (begun.code.as_str(), begun.host_name.as_str()),
            ("ABCD-EFGH", "build server")
        );
        assert!(!Tool::Cursor.config_path(&home).exists());

        let connected = finish(&core, &home, &begun.request).unwrap();
        assert_eq!(connected.pairing_name, "Cursor");
        assert_eq!(keefast_token(&home).as_deref(), Some("kfa_test-token"));
        let config = std::fs::read_to_string(Tool::Cursor.config_path(&home)).unwrap();
        assert!(config.contains(&host.url));
        assert_eq!(core.agent_hosts().requested_count(), 0);
        assert_eq!(
            host.asked(),
            [
                "/connect/requests",
                "/connect/requests/r1/wait",
                "/connect/requests/r1/confirm"
            ]
        );
    }

    #[test]
    fn a_denied_request_writes_nothing_and_says_so() {
        let (core, _) = core();
        let host = FakeHost::answering(r#"{"state":"denied"}"#);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        let error = finish(&core, &home, &begun.request).unwrap_err();

        assert_eq!(error.kind, ErrorKind::Cancelled);
        assert!(error.message.contains("denied"), "{}", error.message);
        // As keefast-agent connect says: the host denies it too for too many wrong codes.
        assert!(
            error.message.contains("typed wrong too many times"),
            "{}",
            error.message
        );
        assert!(!Tool::Cursor.config_path(&home).exists());
        assert!(!host.confirmed());
    }

    #[test]
    fn a_request_given_up_on_neither_writes_nor_confirms_what_is_approved_after() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        cancel(&core, &begun.request);
        let error = finish(&core, &home, &begun.request).unwrap_err();

        assert_eq!(error.kind, ErrorKind::Cancelled);
        assert!(error.message.contains("no pairing"), "{}", error.message);
        assert!(!Tool::Cursor.config_path(&home).exists());
        assert!(!host.confirmed(), "unconfirmed, the host makes no pairing");
    }

    #[cfg(unix)]
    #[test]
    fn a_config_that_cant_be_written_once_approved_is_never_confirmed() {
        use std::os::unix::fs::PermissionsExt;

        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        let dir = Tool::Cursor.config_path(&home).parent().unwrap().to_owned();
        std::fs::create_dir_all(&dir).unwrap();
        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        let error = finish(&core, &home, &begun.request).unwrap_err();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(error.message.contains("made none"), "{}", error.message);
        assert!(!host.confirmed());
        assert!(!Tool::Cursor.config_path(&home).exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_config_directory_that_cant_be_written_is_refused_before_asking() {
        use std::os::unix::fs::PermissionsExt;

        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        let dir = Tool::Cursor.config_path(&home).parent().unwrap().to_owned();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        let refused = request(&core, &home, &id, AiTool::Cursor, "");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(refused.is_err());
        assert!(host.asked().is_empty());
    }

    #[test]
    fn a_confirmation_the_host_refuses_takes_the_server_back_out_of_the_config() {
        let (core, _) = core();
        let host = FakeHost::confirming(
            APPROVED,
            (
                "503 Service Unavailable",
                r#"{"error":"locked","message":"the Vault is locked, and Agent pairings are kept in it: unlock it first"}"#,
            ),
        );
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        let error = finish(&core, &home, &begun.request).unwrap_err();

        assert!(
            error.message.contains("made no pairing"),
            "{}",
            error.message
        );
        assert!(error.message.contains("locked"), "{}", error.message);
        assert!(error.message.contains("back out"), "{}", error.message);
        assert_eq!(keefast_token(&home), None);
    }

    /// The token of another host's pairing, which the tool's config held before.
    const OTHER_HOSTS_TOKEN: &str = "kfa_LIVE-token-of-ANOTHER-host";

    /// Cursor's config under `home` reaches another Headless host with that host's token.
    fn connected_elsewhere(home: &Home) {
        let elsewhere = Target::HeadlessHost {
            url: "https://another-host.example.net".to_owned(),
            ca: None,
        };
        connect::connect(home, Tool::Cursor, &elsewhere, OTHER_HOSTS_TOKEN).unwrap();
    }

    #[test]
    fn the_confirmation_names_the_token_the_config_held_only_by_its_hash() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        connected_elsewhere(&home);

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        finish(&core, &home, &begun.request).unwrap();

        let bodies = host.bodies.lock().unwrap().clone();
        assert!(host.confirmed());
        for body in &bodies {
            assert!(!body.contains(OTHER_HOSTS_TOKEN), "{body}");
        }
        assert!(
            bodies
                .iter()
                .any(|body| body.contains(&keefast_agent::token_hash(OTHER_HOSTS_TOKEN))),
            "{bodies:?}"
        );
    }

    #[test]
    fn a_confirmation_the_host_refuses_puts_back_the_server_the_config_held() {
        let (core, _) = core();
        let host = FakeHost::confirming(APPROVED, LOCKED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        connected_elsewhere(&home);

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        let error = finish(&core, &home, &begun.request).unwrap_err();

        assert!(
            error.message.contains("made no pairing"),
            "{}",
            error.message
        );
        assert!(error.message.contains("put back"), "{}", error.message);
        assert_eq!(keefast_token(&home).as_deref(), Some(OTHER_HOSTS_TOKEN));
        assert_eq!(host.confirmations(), 1, "a refusal is final");
    }

    #[test]
    fn a_proxy_error_on_confirming_is_asked_again() {
        let (core, _) = core();
        let host = FakeHost::confirming_in_turn(APPROVED, &[PROXY_ERROR, CONFIRMED]);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        let connected = finish(&core, &home, &begun.request).unwrap();

        assert_eq!(connected.pairing_name, "Cursor");
        assert_eq!(host.confirmations(), 2);
        assert_eq!(keefast_token(&home).as_deref(), Some("kfa_test-token"));
    }

    #[test]
    fn a_confirmation_never_answered_leaves_the_config_written_and_says_the_pairing_may_exist() {
        let (core, _) = core();
        let host = FakeHost::confirming(APPROVED, PROXY_ERROR);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        connected_elsewhere(&home);

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        let error = finish(&core, &home, &begun.request).unwrap_err();

        assert!(
            error.message.contains("may or may not"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("pairing revoke"),
            "{}",
            error.message
        );
        assert!(
            !error.message.contains("made no pairing"),
            "{}",
            error.message
        );
        assert!(
            error
                .message
                .contains("keefast wrote why to its error output"),
            "{}",
            error.message
        );
        assert!(host.confirmations() > 1, "asked again");
        assert_eq!(keefast_token(&home).as_deref(), Some("kfa_test-token"));
    }

    #[test]
    fn a_request_made_here_is_marked_even_when_the_host_offered_it_before_answering() {
        let (core, recorder) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        // The host tells its Approvers before it answers the requester: the offer is here first.
        agent_hosts::heard(
            &core,
            &id,
            ApproverClientEvent::PairingRequest {
                id: "r1".to_owned(),
                seconds_left: 60,
                request: PairingRequestPrompt {
                    tool: "cursor".to_owned(),
                    tool_name: "Cursor".to_owned(),
                    name: "Cursor".to_owned(),
                    source: None,
                    groups: Vec::new(),
                    agent_group: None,
                    hidden_groups: Vec::new(),
                },
            },
        );
        let told = recorder.events.lock().unwrap().len();

        request(&core, &home, &id, AiTool::Cursor, "").unwrap();

        // The UI may have read the request as a stranger's in between: it is told to read again.
        assert!(recorder.events.lock().unwrap().len() > told);
        let hosts = core.agent_hosts();
        assert!(hosts.started_here(hosts.front_pairing_request().unwrap()));
    }

    #[test]
    fn connecting_over_a_pairing_of_the_same_host_says_it_is_still_there() {
        let (core, _) = core();
        let host = FakeHost::confirming(
            APPROVED,
            ("200 OK", r#"{"pairing":"Cursor 2","replaced":"Cursor"}"#),
        );
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        let target = Target::HeadlessHost {
            url: host.url.clone(),
            ca: None,
        };
        connect::connect(&home, Tool::Cursor, &target, "kfa_the-old-token").unwrap();

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        let connected = finish(&core, &home, &begun.request).unwrap();

        assert_eq!(connected.pairing_name, "Cursor 2");
        assert!(
            connected
                .notes
                .iter()
                .any(|note| note.contains("“Cursor” on build server")
                    && note.contains("still there")),
            "{:?}",
            connected.notes
        );
    }

    /// A Vault on this computer, unlocked in `core`, with an Agent group, its file in `dir`.
    fn vault_here(core: &AppCore, dir: &Path) -> keefast_workspace::VaultId {
        let path = dir.join("vault.kdbx");
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../fixtures/keepassxc-kdbx4.kdbx"
            ),
            &path,
        )
        .unwrap();
        core.update(|workspace| {
            let vault = workspace
                .open_vault(
                    &VaultLocation::Local(path),
                    &UnlockSecrets::password("fixture-password"),
                )
                .unwrap();
            let root = workspace.vault(vault).unwrap().vault().root().id();
            let agents = workspace.create_group(vault, root, "Agents").unwrap();
            workspace.set_agent_group(vault, agents).unwrap();
            vault
        })
    }

    #[test]
    fn connecting_over_an_agent_pairing_of_an_unlocked_vault_here_revokes_it_and_its_standing_approvals()
     {
        let (core, _) = core();
        let dir = tempfile::tempdir().unwrap();
        let vault = vault_here(&core, dir.path());
        let (old, replaced) = core.update(|workspace| {
            let made = workspace
                .create_agent_pairing(vault, "Cursor", Vec::new(), false)
                .unwrap();
            workspace
                .set_standing_approval(
                    vault,
                    made.pairing.id(),
                    keefast_agent::StandingApproval {
                        group: made.pairing.group(),
                        ends_at: None,
                        shells: false,
                    },
                )
                .unwrap();
            (made.token, made.pairing.id().clone())
        });
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        let here = Target::HeadlessHost {
            url: "http://127.0.0.1:7807".to_owned(),
            ca: None,
        };
        connect::connect(&home, Tool::Cursor, &here, &old).unwrap();

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        let connected = finish(&core, &home, &begun.request).unwrap();

        assert!(
            connected
                .notes
                .iter()
                .any(|note| note.contains("“Cursor”") && note.contains("revoked")),
            "{:?}",
            connected.notes
        );
        let left = core.read(|workspace| {
            workspace
                .readable_vaults()
                .filter_map(|open| {
                    keefast_agent::AgentSettings::of(open.vault())
                        .pairing_with_token(&old)
                        .map(|pairing| pairing.name().to_owned())
                })
                .count()
        });
        assert_eq!(left, 0);
        let approvals = core.read(|workspace| {
            workspace
                .agent_settings(vault)
                .unwrap()
                .standing_approvals(&replaced)
                .filter_map(keefast_agent::StandingApprovalItem::approval)
                .count()
        });
        assert_eq!(
            approvals, 0,
            "no Standing approval outlives the replaced pairing"
        );
    }

    #[test]
    fn connecting_over_a_gateway_pairing_of_a_vault_here_leaves_it_paired() {
        let (core, _) = core();
        let dir = tempfile::tempdir().unwrap();
        let vault = vault_here(&core, dir.path());
        let old = core.update(|workspace| {
            workspace
                .create_gateway_pairing(vault, "Browser", Vec::new(), false)
                .unwrap()
                .token
        });
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        let here = Target::HeadlessHost {
            url: "http://127.0.0.1:7807".to_owned(),
            ca: None,
        };
        connect::connect(&home, Tool::Cursor, &here, &old).unwrap();

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        let connected = finish(&core, &home, &begun.request).unwrap();

        assert!(
            connected
                .notes
                .iter()
                .any(|note| note.contains("Gateway pairing “Browser”")
                    && note.contains("still paired")),
            "{:?}",
            connected.notes
        );
        let paired = core.read(|workspace| {
            workspace
                .agent_settings(vault)
                .unwrap()
                .pairing_with_token(&old)
                .map(|pairing| pairing.name().to_owned())
        });
        assert_eq!(paired.as_deref(), Some("Browser"));
    }

    /// The host offering its Approvers the pairing request `id` for Cursor, from `192.0.2.7`.
    fn offered(id: &str) -> ApproverClientEvent {
        ApproverClientEvent::PairingRequest {
            id: id.to_owned(),
            seconds_left: 60,
            request: PairingRequestPrompt {
                tool: "cursor".to_owned(),
                tool_name: "Cursor".to_owned(),
                name: "Cursor".to_owned(),
                source: Some("192.0.2.7".to_owned()),
                groups: Vec::new(),
                agent_group: None,
                hidden_groups: Vec::new(),
            },
        }
    }

    fn approving(code: &str) -> PairingRequestAnswer {
        PairingRequestAnswer {
            approve: true,
            code: code.to_owned(),
            ..PairingRequestAnswer::default()
        }
    }

    #[test]
    fn a_request_started_here_is_approved_with_its_own_code_and_nothing_typed() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let begun = request(&core, &Home::at(home_dir.path()), &id, AiTool::Cursor, "").unwrap();
        agent_hosts::heard(&core, &id, offered(&begun.request));

        // What the dialog shows carries no code: the host never sent one.
        let shown = {
            let hosts = core.agent_hosts();
            let front = hosts.front_pairing_request().unwrap();
            super::super::agent_hosts::PendingAgentPairingRequest::of(
                front,
                0,
                hosts.started_here(front),
            )
        };
        let shown = serde_json::to_value(shown).unwrap();
        assert_eq!(shown["startedHere"], true);
        assert!(shown.get("code").is_none(), "{shown}");

        agent_hosts::answer_agent_pairing_request(&core, &id, &begun.request, &approving(""))
            .unwrap();

        let answers = host.answers(&begun.request);
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0]["approve"], true);
        assert_eq!(answers[0]["code"], begun.code.as_str());
    }

    #[test]
    fn a_request_from_elsewhere_is_approved_with_the_code_typed() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        agent_hosts::heard(&core, &id, offered("r1"));
        {
            let hosts = core.agent_hosts();
            assert!(!hosts.started_here(hosts.front_pairing_request().unwrap()));
        }

        agent_hosts::answer_agent_pairing_request(&core, &id, "r1", &approving("wxyz wxyz"))
            .unwrap();

        assert_eq!(host.answers("r1")[0]["code"], "wxyz wxyz");
    }

    #[test]
    fn the_code_of_a_request_started_here_goes_only_to_the_host_that_gave_it() {
        let (core, _) = core();
        let issuer = FakeHost::issuing("AAAA-AAAA");
        let other = FakeHost::issuing("BBBB-BBBB");
        let issuer_id = added(&core, &issuer.url);
        let other_id = added(&core, &other.url);
        let home_dir = tempfile::tempdir().unwrap();
        let begun = request(
            &core,
            &Home::at(home_dir.path()),
            &issuer_id,
            AiTool::Cursor,
            "",
        )
        .unwrap();
        // The other host offers a request of its own under the same id.
        agent_hosts::heard(&core, &other_id, offered(&begun.request));
        {
            let hosts = core.agent_hosts();
            let front = hosts.front_pairing_request().unwrap();
            assert_eq!(front.host, other_id);
            assert!(!hosts.started_here(front));
        }

        agent_hosts::answer_agent_pairing_request(
            &core,
            &other_id,
            &begun.request,
            &approving("wxyz wxyz"),
        )
        .unwrap();

        assert_eq!(other.answers(&begun.request)[0]["code"], "wxyz wxyz");
        assert!(issuer.answers(&begun.request).is_empty());
    }

    #[test]
    fn requests_started_here_on_two_hosts_under_one_id_each_go_with_their_own_code() {
        let (core, _) = core();
        let first = FakeHost::issuing("AAAA-AAAA");
        let second = FakeHost::issuing("BBBB-BBBB");
        let first_id = added(&core, &first.url);
        let second_id = added(&core, &second.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        let one = request(&core, &home, &first_id, AiTool::Cursor, "").unwrap();
        let two = request(&core, &home, &second_id, AiTool::Cursor, "").unwrap();
        assert_eq!(one.request, two.request);
        agent_hosts::heard(&core, &second_id, offered(&two.request));
        {
            let hosts = core.agent_hosts();
            assert!(hosts.started_here(hosts.front_pairing_request().unwrap()));
        }

        agent_hosts::answer_agent_pairing_request(&core, &second_id, &two.request, &approving(""))
            .unwrap();

        assert_eq!(second.answers(&two.request)[0]["code"], "BBBB-BBBB");
    }

    #[test]
    fn a_wrong_code_keeps_the_request_waiting_and_says_so() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        agent_hosts::heard(&core, &id, offered("wrong"));

        let error =
            agent_hosts::answer_agent_pairing_request(&core, &id, "wrong", &approving("AAAA-AAAA"))
                .unwrap_err();

        assert_eq!(error.kind, ErrorKind::WrongCode);
        assert!(
            error.message.contains("isn't the code"),
            "{}",
            error.message
        );
        assert_eq!(core.agent_hosts().pairing_requests_waiting(), 1);
    }

    #[test]
    fn a_request_denied_for_too_many_wrong_codes_goes_and_says_why() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        agent_hosts::heard(&core, &id, offered("denied"));

        let error = agent_hosts::answer_agent_pairing_request(
            &core,
            &id,
            "denied",
            &approving("AAAA-AAAA"),
        )
        .unwrap_err();

        assert_eq!(error.kind, ErrorKind::Conflict);
        assert!(
            error.message.contains("wrong too many times"),
            "{}",
            error.message
        );
        assert_eq!(core.agent_hosts().pairing_requests_waiting(), 0);
    }

    #[test]
    fn requests_made_here_are_marked_shown_first_and_few_are_kept() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());

        // A stranger's request arrives first, then the one this desktop made.
        agent_hosts::heard(&core, &id, offered("stranger"));
        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        agent_hosts::heard(&core, &id, offered(&begun.request));
        {
            let hosts = core.agent_hosts();
            let front = hosts.front_pairing_request().unwrap();
            assert_eq!(front.id, begun.request);
            assert!(hosts.started_here(front));
        }
        agent_hosts::heard(
            &core,
            &id,
            ApproverClientEvent::Dismissed {
                id: begun.request.clone(),
            },
        );
        {
            let hosts = core.agent_hosts();
            let front = hosts.front_pairing_request().unwrap();
            assert_eq!(front.id, "stranger");
            assert!(!hosts.started_here(front));
        }

        for _ in 0..agent_hosts::MAX_REQUESTED + 3 {
            request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        }
        assert_eq!(
            core.agent_hosts().requested_count(),
            agent_hosts::MAX_REQUESTED
        );
    }

    #[test]
    fn a_tool_that_cant_reach_a_host_elsewhere_is_refused_before_asking() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());

        for tool in [AiTool::ClaudeDesktop, AiTool::Other] {
            let error = request(&core, &home, &id, tool, "").unwrap_err();
            assert_eq!(error.kind, ErrorKind::Invalid);
        }
        let gone = request(&core, &home, "no-such-host", AiTool::Cursor, "").unwrap_err();
        assert_eq!(gone.kind, ErrorKind::NotFound);
        assert!(host.asked().is_empty());
    }

    #[test]
    fn a_config_connect_couldnt_change_is_refused_before_asking() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        let config = Tool::Cursor.config_path(&home);
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "{ not json").unwrap();

        let error = request(&core, &home, &id, AiTool::Cursor, "").unwrap_err();

        assert_eq!(error.kind, ErrorKind::Invalid);
        assert!(host.asked().is_empty());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "{ not json");
    }

    #[test]
    fn a_pairing_request_from_a_host_waits_after_its_prompts_and_goes_when_dismissed() {
        let (core, _) = core();
        let id = added(&core, "http://127.0.0.1:9");
        let offered = ApproverClientEvent::PairingRequest {
            id: "r1".to_owned(),
            seconds_left: 60,
            request: PairingRequestPrompt {
                tool: "cursor".to_owned(),
                tool_name: "Cursor".to_owned(),
                name: "Cursor".to_owned(),
                source: Some("192.0.2.7".to_owned()),
                groups: Vec::new(),
                agent_group: None,
                hidden_groups: Vec::new(),
            },
        };

        agent_hosts::heard(&core, &id, offered.clone());
        agent_hosts::heard(&core, &id, offered);
        {
            let hosts = core.agent_hosts();
            assert_eq!(hosts.pairing_requests_waiting(), 1);
            assert_eq!(hosts.front_pairing_request().unwrap().id, "r1");
        }

        agent_hosts::heard(
            &core,
            &id,
            ApproverClientEvent::Dismissed {
                id: "r1".to_owned(),
            },
        );
        assert_eq!(core.agent_hosts().pairing_requests_waiting(), 0);
    }

    #[test]
    fn answering_a_pairing_request_on_a_host_out_of_reach_keeps_it_waiting() {
        let (core, _) = core();
        let id = added(&core, "http://127.0.0.1:9");
        agent_hosts::heard(
            &core,
            &id,
            ApproverClientEvent::PairingRequest {
                id: "r1".to_owned(),
                seconds_left: 60,
                request: PairingRequestPrompt {
                    tool: "cursor".to_owned(),
                    tool_name: "Cursor".to_owned(),
                    name: "Cursor".to_owned(),
                    source: None,
                    groups: Vec::new(),
                    agent_group: None,
                    hidden_groups: Vec::new(),
                },
            },
        );
        let answer = approving("ABCD-EFGH");

        let error =
            agent_hosts::answer_agent_pairing_request(&core, &id, "r1", &answer).unwrap_err();

        assert_eq!(error.kind, ErrorKind::Unavailable);
        assert_eq!(core.agent_hosts().pairing_requests_waiting(), 1);
    }
}
