//! Connect an AI tool on this machine to a Headless host this desktop is an Approver for (ADR
//! 0016 "Narrow by default"; ticket #225): the same pairing request `keefast-agent connect`
//! makes, approved here in the app, like on any Approver.
//!
//! - **The host makes the pairing, not this desktop.** The desktop asks the host for one and
//!   shows the code; the host offers the request to its Approvers, this desktop among them, which
//!   answer the three Connect questions. Nothing is paired until one approves.
//! - **The config is checked before asking, and written once approved.** If writing it fails,
//!   the host is asked to revoke the pairing; when it can't be, the error says to revoke it by
//!   hand.
//! - **Only this desktop holds the request's verifier,** in memory, until the request is
//!   answered: the token is handed to it once. A request given up on (`cancel`) is denied if
//!   this desktop can still answer it, and whatever is approved after is revoked, not written.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use keefast_agent::connect::{self, Home, Target};
use keefast_agent::pairing_request::PairingRequestAnswer;
use keefast_agent::pairing_request_client::{Refusal, RequestError, request_pairing};
use serde::Serialize;
use specta::Type;

use super::Core;
use super::connect::{AiTool, connect_error, home, shell_outcome};
use crate::agent_hosts::{self, Requested};
use crate::core::AppCore;
use crate::error::{ApiError, ApiResult, ErrorKind};

/// A pairing request asked of a host: the code to compare with the Approver's.
#[derive(Debug, Clone, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RequestedAiToolPairing {
    /// The request, for `finish_ai_tool_pairing` and `cancel_ai_tool_pairing`.
    pub request: String,
    pub host_name: String,
    /// The code the Approver shows with the request, as people read it: `ABCD-EFGH`.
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
    /// What the user should know.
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
                Refusal::NoApprover | Refusal::Locked | Refusal::Other => ErrorKind::Unavailable,
                Refusal::TooMany => ErrorKind::Conflict,
                Refusal::Bad => ErrorKind::Invalid,
            };
            ApiError::new(kind, message(&text))
        }
        RequestError::Denied => ApiError::new(
            ErrorKind::Cancelled,
            "The pairing request was denied on the Approver. Nothing was written.",
        ),
        RequestError::Expired => ApiError::new(
            ErrorKind::Cancelled,
            "Nobody approved the pairing request in time. Nothing was written.",
        ),
        RequestError::Gone => ApiError::new(
            ErrorKind::NotFound,
            "The host lost track of the pairing request. Nothing was written: connect again.",
        ),
        RequestError::Unreachable(why) => ApiError::new(
            ErrorKind::Unavailable,
            "The Agent host couldn't be reached. Nothing was written.",
        )
        .with_detail(why),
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
    core.agent_hosts().requested.push(Requested {
        tool,
        host: host.to_owned(),
        host_name,
        target,
        cancelled: Arc::new(AtomicBool::new(false)),
        request: Arc::new(request),
    });
    Ok(begun)
}

/// Waits for the answer to the pairing request `id` and, once approved, writes the tool's config
/// under `home` with the token. It blocks until the request is answered or expires.
pub fn finish(core: &AppCore, home: &Home, id: &str) -> ApiResult<ConnectedRemoteAiTool> {
    let (tool, host_name, target, cancelled, request) = {
        let hosts = core.agent_hosts();
        let requested = hosts
            .requested
            .iter()
            .find(|requested| requested.request.id == id)
            .ok_or_else(|| {
                ApiError::new(
                    ErrorKind::NotFound,
                    "That pairing request is over: connect again.",
                )
            })?;
        (
            requested.tool,
            requested.host_name.clone(),
            requested.target.clone(),
            Arc::clone(&requested.cancelled),
            Arc::clone(&requested.request),
        )
    };
    let waited = request.wait();
    core.agent_hosts()
        .requested
        .retain(|requested| requested.request.id != id);
    let approved = waited.map_err(request_error)?;
    if cancelled.load(Ordering::SeqCst) {
        let _ = request.undo();
        return Err(ApiError::new(
            ErrorKind::Cancelled,
            "Connecting was stopped: the pairing approved meanwhile is revoked.",
        ));
    }
    let connected = match connect::connect(home, tool, &target, &approved.token) {
        Ok(connected) => connected,
        Err(error) => {
            let failed = connect_error(error);
            let message = match request.undo() {
                Ok(()) => format!(
                    "{} The Agent pairing “{}” the host made is revoked.",
                    failed.message, approved.pairing
                ),
                Err(why) => format!(
                    "{} The Agent pairing “{}” couldn't be revoked on {host_name} ({why}): \
                     revoke it there by hand.",
                    failed.message, approved.pairing
                ),
            };
            return Err(ApiError::new(failed.kind, message));
        }
    };
    let mut notes = connected.notes.clone();
    let shell_file = shell_outcome(&connected.shell, &mut notes);
    Ok(ConnectedRemoteAiTool {
        pairing_name: approved.pairing,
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
/// revokes whatever is approved after instead of writing it.
pub fn cancel(core: &AppCore, id: &str) {
    let host = {
        let hosts = core.agent_hosts();
        let Some(requested) = hosts
            .requested
            .iter()
            .find(|requested| requested.request.id == id)
        else {
            return;
        };
        requested.cancelled.store(true, Ordering::SeqCst);
        requested.host.clone()
    };
    let deny = PairingRequestAnswer {
        approve: false,
        name: String::new(),
        scope: Vec::new(),
        unattended: false,
        shells: false,
    };
    // Best effort: another Approver may have answered it, or it may not be offered here.
    let _ = agent_hosts::answer_agent_pairing_request(core, &host, id, &deny);
}

/// Asks the Agent host `host` for an Agent pairing for `tool` on this machine, called `name`
/// (the tool's name if empty), and gives the code to compare with the one the Approver shows.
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
    use std::sync::Mutex;

    use keefast_agent::approver_client::ApproverClientEvent;
    use keefast_agent::connect::Tool;
    use keefast_agent::pairing_request::PairingRequestPrompt;

    use super::*;
    use crate::core::tests::core;

    /// A Headless host on this machine that answers pairing requests as `wait` says, and keeps
    /// the paths asked of it.
    struct FakeHost {
        url: String,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl FakeHost {
        fn answering(wait: &'static str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let asked = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&asked);
            std::thread::spawn(move || {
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
                        "/connect/requests" => (
                            "201 Created",
                            r#"{"id":"r1","code":"ABCD-EFGH","seconds_left":60}"#,
                        ),
                        "/connect/requests/r1/wait" => ("200 OK", wait),
                        "/connect/requests/r1/undo" => ("204 No Content", ""),
                        _ => ("404 Not Found", ""),
                    };
                    log.lock().unwrap().push(path);
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                        answer.len()
                    );
                }
            });
            Self { url, asked }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    const APPROVED: &str = r#"{"state":"approved","token":"kfa_test-token","pairing":"Cursor"}"#;

    fn added(core: &Arc<AppCore>, url: &str) -> String {
        agent_hosts::add(core, "build server", url, "kfapprover_test-token", None)
            .unwrap()
            .id
    }

    #[test]
    fn connecting_a_tool_to_a_host_shows_the_code_and_writes_its_config_once_approved() {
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
        let config = std::fs::read_to_string(Tool::Cursor.config_path(&home)).unwrap();
        assert!(config.contains("kfa_test-token") && config.contains(&host.url));
        assert!(core.agent_hosts().requested.is_empty());
        assert!(!host.asked().iter().any(|path| path.ends_with("/undo")));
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
        assert!(!Tool::Cursor.config_path(&home).exists());
    }

    #[test]
    fn a_request_given_up_on_revokes_what_is_approved_after_and_writes_nothing() {
        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());

        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        cancel(&core, &begun.request);
        let error = finish(&core, &home, &begun.request).unwrap_err();

        assert_eq!(error.kind, ErrorKind::Cancelled);
        assert!(!Tool::Cursor.config_path(&home).exists());
        assert!(
            host.asked()
                .iter()
                .any(|path| path == "/connect/requests/r1/undo")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_config_that_cant_be_written_once_approved_revokes_the_pairing_on_the_host() {
        use std::os::unix::fs::PermissionsExt;

        let (core, _) = core();
        let host = FakeHost::answering(APPROVED);
        let id = added(&core, &host.url);
        let home_dir = tempfile::tempdir().unwrap();
        let home = Home::at(home_dir.path());
        let begun = request(&core, &home, &id, AiTool::Cursor, "").unwrap();
        let dir = Tool::Cursor.config_path(&home).parent().unwrap().to_owned();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();

        let error = finish(&core, &home, &begun.request).unwrap_err();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert!(error.message.contains("is revoked"), "{}", error.message);
        assert!(
            host.asked()
                .iter()
                .any(|path| path == "/connect/requests/r1/undo")
        );
        assert!(!Tool::Cursor.config_path(&home).exists());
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
                code: "ABCD-EFGH".to_owned(),
                tool: "cursor".to_owned(),
                tool_name: "Cursor".to_owned(),
                name: "Cursor".to_owned(),
                source: Some("192.0.2.7".to_owned()),
                groups: Vec::new(),
                agent_group: None,
            },
        };

        agent_hosts::heard(&core, &id, offered.clone());
        agent_hosts::heard(&core, &id, offered);
        {
            let hosts = core.agent_hosts();
            assert_eq!(hosts.pairing_requests_waiting(), 1);
            assert_eq!(
                hosts.front_pairing_request().unwrap().request.code,
                "ABCD-EFGH"
            );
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
                    code: "ABCD-EFGH".to_owned(),
                    tool: "cursor".to_owned(),
                    tool_name: "Cursor".to_owned(),
                    name: "Cursor".to_owned(),
                    source: None,
                    groups: Vec::new(),
                    agent_group: None,
                },
            },
        );
        let answer = PairingRequestAnswer {
            approve: true,
            name: String::new(),
            scope: Vec::new(),
            unattended: false,
            shells: false,
        };

        let error =
            agent_hosts::answer_agent_pairing_request(&core, &id, "r1", &answer).unwrap_err();

        assert_eq!(error.kind, ErrorKind::Unavailable);
        assert_eq!(core.agent_hosts().pairing_requests_waiting(), 1);
    }
}
