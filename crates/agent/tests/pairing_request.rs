//! Connecting an AI tool on another machine (spec #213 seam 3, ADR 0016 "Narrow by default"):
//! `keefast-agent serve` in-process on loopback, `keefast-agent connect`'s requester side
//! (`pairing_request_client::connect_tool`) writing a tool's config in a temporary home
//! directory, and a paired Approver reading its event stream and answering over HTTP, as the
//! desktop does. What is asserted is what the user, the Approver, the tool's config, the Vault and
//! the audit log see. Above all: a pairing is in the Vault only once its requester confirmed it
//! holds the token.

mod support;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use keefast_agent::admin::{self, AdminReply, AdminRequest, PairingCreate};
use keefast_agent::approver_client::{
    AgentHost, AnswerPromptError, PairingRequestAnswerError, answer_pairing_request,
};
use keefast_agent::connect::{ConnectError, Home, Tool};
use keefast_agent::host::HeadlessHost;
use keefast_agent::listen::Listen;
use keefast_agent::oauth::{MAX_WRONG_CODES, OAuthServer};
use keefast_agent::pairing_request::{PairingRequestAnswer, challenge_of};
use keefast_agent::pairing_request_client::{
    PutBack, Refusal, RemoteConnectError, RemoteConnected, RemoteHost, RequestError, connect_tool,
};
use keefast_agent::serve::McpEndpoint;
use keefast_agent::{
    AgentError, AgentPairing, AgentReply, AgentRequest, AgentSettingsExt, ApproverCredentials,
    ApproverHub, AuditAction, AuditOutcome, StandingApproval, StandingApprovalItem, UseSecrets,
};
use keefast_core::{EntryFields, GroupId};
use keefast_workspace::{LocalStorage, UnlockSecrets, Workspace};
use secrecy::SecretString;
use serde_json::{Value, json};
use support::{FakeClock, FakeSecretStore, KEEPASSXC_KDBX4, PASSWORD, VaultFile};

/// A Headless host serving a Vault with an Agent group `Agents` and a Group `Dev` holding an
/// Entry, unlocked, with an Approver paired as `laptop`; and a temporary home directory for
/// the machine `keefast-agent connect` runs on.
struct Served {
    host: Arc<HeadlessHost>,
    endpoint: McpEndpoint,
    laptop: String,
    dev: GroupId,
    root: GroupId,
    home: tempfile::TempDir,
    file: VaultFile,
    /// The code each request was given, by its id, as its requester was told it.
    codes: Arc<Mutex<HashMap<String, String>>>,
}

/// A host started on `file`, unlocked, giving Approvers `timeout`.
async fn start_host(
    file: &VaultFile,
    timeout: Duration,
    pairing_requests: bool,
    clock: Option<&Arc<FakeClock>>,
) -> Arc<HeadlessHost> {
    let workspace = match clock {
        Some(clock) => Workspace::with_clock(Arc::new(LocalStorage), clock.clone()),
        None => Workspace::new(Arc::new(LocalStorage)),
    };
    let (host, _) = HeadlessHost::start(
        workspace,
        keefast_agent::host::HostConfig {
            location: file.location(),
            unattended: None,
            secret_store: Arc::new(FakeSecretStore::default()),
            audit_log: file.audit_log(),
            approvers: ApproverHub::with_timeout(timeout),
            approver_credentials: ApproverCredentials::in_memory(),
            oauth: OAuthServer::in_memory(),
            pairing_requests,
        },
    );
    let unlocking = Arc::clone(&host);
    tokio::task::spawn_blocking(move || {
        unlocking.unlock(UnlockSecrets::password(PASSWORD)).unwrap()
    })
    .await
    .unwrap();
    host
}

impl Served {
    /// With Approvers given `timeout` to answer.
    async fn start(timeout: Duration) -> Self {
        Self::start_with(timeout, true).await
    }

    async fn start_with(timeout: Duration, pairing_requests: bool) -> Self {
        Self::start_clocked(timeout, pairing_requests, None).await
    }

    /// With the host's Workspace on `clock`, when given.
    async fn start_clocked(
        timeout: Duration,
        pairing_requests: bool,
        clock: Option<&Arc<FakeClock>>,
    ) -> Self {
        support::install_tls_provider();
        let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
        let (dev, root) = {
            let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
            let root = workspace.readable_vault(vault).unwrap().vault().root().id();
            let agents = workspace.create_group(vault, root, "Agents").unwrap();
            workspace.set_agent_group(vault, agents).unwrap();
            let dev = workspace.create_group(vault, root, "Dev").unwrap();
            let fields = EntryFields {
                title: "GitHub".to_owned(),
                password: SecretString::from("ghp_dev-secret-value-0123"),
                ..EntryFields::default()
            };
            workspace.create_entry(vault, dev, &fields).unwrap();
            workspace.save_vault(vault).unwrap();
            (dev, root)
        };
        let host = start_host(&file, timeout, pairing_requests, clock).await;
        let listen = Listen::new("127.0.0.1:0", None, None).unwrap();
        let endpoint = McpEndpoint::start(Arc::clone(&host), &listen)
            .await
            .unwrap();
        let (_, laptop) = host.approver_credentials().pair("laptop", 0).unwrap();
        Self {
            host,
            endpoint,
            laptop: laptop.to_string(),
            dev,
            root,
            home: tempfile::tempdir().unwrap(),
            file,
            codes: Arc::default(),
        }
    }

    /// The code the requester of `id` was given, as it printed it.
    fn code_of(&self, id: &str) -> String {
        self.codes.lock().unwrap()[id].clone()
    }

    fn url(&self, path: &str) -> String {
        self.endpoint.url().replace("/mcp", path)
    }

    fn remote(&self) -> RemoteHost {
        RemoteHost::at(&self.url("")).unwrap()
    }

    fn home(&self) -> Home {
        Home::at(self.home.path())
    }

    async fn approver_stream(&self) -> ApproverStream {
        let response = reqwest::Client::new()
            .get(self.url("/approver/events"))
            .header("authorization", format!("Bearer {}", self.laptop))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        ApproverStream {
            response,
            buffer: String::new(),
            seen: String::new(),
        }
    }

    /// Answers the pairing request `id` as the `laptop` Approver, typing the code its requester
    /// printed when approving with none given: the status and the reply.
    async fn answer(&self, id: &str, mut answer: Value) -> (u16, String) {
        if answer["approve"] == true && answer.get("code").is_none() {
            let code = self.codes.lock().unwrap().get(id).cloned();
            if let Some(code) = code {
                answer["code"] = Value::String(code);
            }
        }
        self.answer_as_sent(id, answer).await
    }

    /// Answers the pairing request `id` as the `laptop` Approver with `answer` as it is.
    async fn answer_as_sent(&self, id: &str, answer: Value) -> (u16, String) {
        let response = reqwest::Client::new()
            .post(self.url(&format!("/approver/pairing-requests/{id}")))
            .header("authorization", format!("Bearer {}", self.laptop))
            .body(answer.to_string())
            .send()
            .await
            .unwrap();
        (
            response.status().as_u16(),
            response.text().await.unwrap_or_default(),
        )
    }

    /// POSTs `body` as JSON to `path`, as a requester with no token does: the status and the
    /// reply.
    async fn post(&self, path: &str, body: Value) -> (u16, String) {
        let response = reqwest::Client::new()
            .post(self.url(path))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        (
            response.status().as_u16(),
            response.text().await.unwrap_or_default(),
        )
    }

    /// Asks for a pairing for Cursor called `name` with `verifier`'s challenge: the request's id.
    async fn ask(&self, name: &str, verifier: &str) -> String {
        let (status, reply) = self
            .post(
                "/connect/requests",
                json!({ "tool": "cursor", "name": name, "challenge": challenge_of(verifier) }),
            )
            .await;
        assert_eq!(status, 201, "{reply}");
        let begun: Value = serde_json::from_str(&reply).unwrap();
        let id = begun["id"].as_str().unwrap().to_owned();
        self.codes
            .lock()
            .unwrap()
            .insert(id.clone(), begun["code"].as_str().unwrap().to_owned());
        id
    }

    /// Waits for the request `id`'s answer as the holder of `verifier`.
    async fn wait(&self, id: &str, verifier: &str) -> (u16, Value) {
        let (status, reply) = self
            .post(
                &format!("/connect/requests/{id}/wait"),
                json!({ "verifier": verifier }),
            )
            .await;
        (status, serde_json::from_str(&reply).unwrap_or(Value::Null))
    }

    /// Confirms the request `id` holds `token`, as the holder of `verifier`.
    async fn confirm(&self, id: &str, verifier: &str, token: &str) -> (u16, Value) {
        let (status, reply) = self
            .post(
                &format!("/connect/requests/{id}/confirm"),
                json!({ "verifier": verifier, "token": token }),
            )
            .await;
        (status, serde_json::from_str(&reply).unwrap_or(Value::Null))
    }

    /// Runs `keefast-agent connect` for `tool` called `name` on a thread of its own, as the
    /// command does: the code it shows comes back on the receiver, then its outcome.
    fn connect(
        &self,
        tool: Tool,
        name: &str,
    ) -> (
        mpsc::Receiver<String>,
        tokio::task::JoinHandle<Result<RemoteConnected, RemoteConnectError>>,
    ) {
        self.connect_then(tool, name, |_, _, _| {})
    }

    /// As [`Self::connect`], running `meanwhile` with the home directory, the request's id and
    /// its code once the code shows, before it waits for the answer.
    fn connect_then(
        &self,
        tool: Tool,
        name: &str,
        meanwhile: impl FnOnce(&Path, &str, &str) + Send + 'static,
    ) -> (
        mpsc::Receiver<String>,
        tokio::task::JoinHandle<Result<RemoteConnected, RemoteConnectError>>,
    ) {
        let (shown, codes) = mpsc::channel();
        let home = self.home();
        let dir = self.home.path().to_owned();
        let remote = self.remote();
        let name = name.to_owned();
        let given = Arc::clone(&self.codes);
        let running = tokio::task::spawn_blocking(move || {
            let mut meanwhile = Some(meanwhile);
            connect_tool(&home, tool, &remote, None, &name, &mut |request| {
                given
                    .lock()
                    .unwrap()
                    .insert(request.id.clone(), request.code.clone());
                if let Some(meanwhile) = meanwhile.take() {
                    meanwhile(&dir, &request.id, &request.code);
                }
                shown.send(request.code.clone()).unwrap();
            })
        });
        (codes, running)
    }

    fn pairing(&self, name: &str) -> Option<AgentPairing> {
        pairing_on(&self.host, name)
    }

    fn pairing_names(&self) -> Vec<String> {
        self.host
            .agent_settings()
            .unwrap()
            .pairings()
            .iter()
            .map(|pairing| pairing.name().to_owned())
            .collect()
    }

    fn records(&self, action: AuditAction) -> Vec<keefast_agent::AuditRecord> {
        self.host
            .audit_records(1000)
            .unwrap()
            .into_iter()
            .filter(|record| record.action == action)
            .collect()
    }

    fn log_text(&self) -> String {
        std::fs::read_to_string(self.file.path.with_file_name("audit.log")).unwrap_or_default()
    }

    /// The `laptop` Approver, as the desktop's client reaches the host.
    fn laptop_host(&self) -> AgentHost {
        AgentHost {
            url: self.endpoint.url(),
            token: zeroize::Zeroizing::new(self.laptop.clone()),
            certificate: None,
        }
    }
}

fn pairing_on(host: &HeadlessHost, name: &str) -> Option<AgentPairing> {
    host.agent_settings()
        .unwrap()
        .pairings()
        .iter()
        .find(|pairing| pairing.name() == name)
        .cloned()
}

/// Approves the request `id` on `host` as `laptop`, typing `code`, with the default answer.
fn approve_on(host: &HeadlessHost, id: &str, code: &str) {
    host.answer_pairing_request(
        id,
        "laptop",
        &PairingRequestAnswer {
            approve: true,
            code: code.to_owned(),
            ..PairingRequestAnswer::default()
        },
    )
    .unwrap();
}

/// The code `keefast-agent connect` shows, once it asked.
async fn shown_code(codes: mpsc::Receiver<String>) -> String {
    tokio::task::spawn_blocking(move || codes.recv_timeout(Duration::from_secs(10)).unwrap())
        .await
        .unwrap()
}

struct ApproverStream {
    response: reqwest::Response,
    buffer: String,
    /// Everything the stream sent so far, as it came.
    seen: String,
}

impl ApproverStream {
    /// The next event: its name and its JSON.
    async fn next(&mut self) -> (String, Value) {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let field = |name: &str| -> String {
                    block
                        .lines()
                        .filter_map(|line| line.strip_prefix(name))
                        .map(str::trim_start)
                        .collect()
                };
                let data = field("data:");
                if data.is_empty() {
                    continue;
                }
                return (field("event:"), serde_json::from_str(&data).unwrap());
            }
            let chunk = tokio::time::timeout(Duration::from_secs(10), self.response.chunk())
                .await
                .expect("an event within 10 s")
                .unwrap()
                .expect("the stream stays open");
            self.buffer.push_str(&String::from_utf8_lossy(&chunk));
            self.seen.push_str(&String::from_utf8_lossy(&chunk));
        }
    }
}

/// The `keefast` server in Cursor's config under `home`, if there is one.
fn cursor_server(home: &Path) -> Option<Value> {
    let path = Tool::Cursor.config_path(&Home::at(home));
    let text = std::fs::read_to_string(path).ok()?;
    let config: Value = serde_json::from_str(&text).unwrap();
    config["mcpServers"].get("keefast").cloned()
}

fn bearer(server: &Value) -> String {
    server["headers"]["Authorization"]
        .as_str()
        .unwrap()
        .strip_prefix("Bearer ")
        .unwrap()
        .to_owned()
}

fn standing(served: &Served, pairing: &AgentPairing) -> Vec<StandingApproval> {
    served
        .host
        .agent_settings()
        .unwrap()
        .standing_approvals(pairing.id())
        .filter_map(StandingApprovalItem::approval)
        .cloned()
        .collect()
}

/// `approvals`, in the order of their Groups' UUIDs.
fn by_group(mut approvals: Vec<StandingApproval>) -> Vec<StandingApproval> {
    approvals.sort_by_key(|approval| approval.group.to_hex());
    approvals
}

/// `pairing`'s Standing approvals, in the order of their Groups' UUIDs.
fn standing_by_group(served: &Served, pairing: &AgentPairing) -> Vec<StandingApproval> {
    by_group(standing(served, pairing))
}

const TIMEOUT: Duration = Duration::from_secs(20);

/// Whether `text` holds `code` in any form an Approver could read it in: as printed, without its
/// dash, or in lower case.
fn holds_code(text: &str, code: &str) -> bool {
    let bare = code.replace('-', "");
    let text = text.to_uppercase();
    text.contains(code) || text.contains(&bare)
}

/// A code that isn't `code`: its first letter changed.
fn not_the(code: &str) -> String {
    let first = if code.starts_with('A') { 'B' } else { 'A' };
    format!("{first}{}", &code[1..])
}

/// A code that isn't `code` only by its last letter.
fn last_letter_changed(code: &str) -> String {
    let last = if code.ends_with('A') { 'B' } else { 'A' };
    format!("{}{last}", &code[..code.len() - 1])
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_shows_a_code_that_no_approver_is_shown_with_the_request() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;

    let (codes, running) = served.connect(Tool::Cursor, "build box");
    let code = shown_code(codes).await;
    let (event, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap().to_owned();
    served.answer(&id, json!({ "approve": false })).await;
    let _ = running.await.unwrap();

    assert_eq!(event, "pairing_request");
    assert_eq!(code.len(), 9, "{code}");
    let request = &offered["request"];
    assert!(request.get("code").is_none(), "{request}");
    approver.next().await;
    assert!(!holds_code(&approver.seen, &code), "{}", approver.seen);
    assert_eq!(request["tool"], "cursor");
    assert_eq!(request["tool_name"], "Cursor");
    assert_eq!(request["name"], "build box");
    assert_eq!(request["source"], "127.0.0.1");
    let paths: Vec<&str> = request["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|group| group["path"].as_str().unwrap())
        .collect();
    assert!(paths.contains(&"Dev"), "{paths:?}");
    assert!(
        paths.contains(&""),
        "the root Group, the Whole Vault: {paths:?}"
    );
    assert!(offered["seconds_left"].as_u64().unwrap() > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approver_approves_with_the_code_connect_printed_and_a_wrong_one_grants_nothing() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let (codes, running) = served.connect(Tool::Cursor, "build box");
    let code = shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap().to_owned();

    let wrong = not_the(&code);
    let (status, reply) = served
        .answer(&id, json!({ "approve": true, "code": wrong }))
        .await;
    assert_eq!(status, 422, "{reply}");
    let refused: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(refused["error"], "wrong_code");
    assert!(!holds_code(&reply, &wrong), "{reply}");
    assert!(served.pairing("build box").is_none());
    assert!(served.pairing_names().is_empty());
    // The whole code counts: its last letter, and nothing after it.
    for almost in [last_letter_changed(&code), format!("{code}ZZ")] {
        let (status, reply) = served
            .answer(&id, json!({ "approve": true, "code": almost }))
            .await;
        assert_eq!(status, 422, "{almost}: {reply}");
    }
    assert!(served.pairing_names().is_empty());

    // Typed as people type it: lower case, a space for the dash.
    let typed = code.to_lowercase().replace('-', " ");
    let (status, reply) = served
        .answer(&id, json!({ "approve": true, "code": typed }))
        .await;
    assert_eq!(status, 204, "{reply}");
    let connected = running.await.unwrap().unwrap();

    assert_eq!(connected.pairing, "build box");
    assert!(served.pairing("build box").is_some());
    let log = served.log_text();
    assert!(!holds_code(&log, &code), "{log}");
    assert!(!holds_code(&log, &wrong), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_without_the_code_is_refused_and_the_request_waits_on() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let verifier = "a-requester-whose-code-nobody-typed";
    let id = served.ask("build box", verifier).await;
    approver.next().await;

    for answer in [
        json!({ "approve": true }),
        json!({ "approve": true, "code": "" }),
    ] {
        let (status, reply) = served.answer_as_sent(&id, answer).await;
        assert_eq!(status, 422, "{reply}");
        assert!(reply.contains("wrong_code"), "{reply}");
    }
    // The desktop's client tells a wrong code from any other refusal.
    let laptop = served.laptop_host();
    let wrong = not_the(&served.code_of(&id));
    let request = id.clone();
    let answered = tokio::task::spawn_blocking(move || {
        answer_pairing_request(
            &laptop,
            &request,
            &PairingRequestAnswer {
                approve: true,
                code: wrong,
                ..PairingRequestAnswer::default()
            },
        )
    })
    .await
    .unwrap();
    assert!(
        matches!(&answered, Err(PairingRequestAnswerError::WrongCode(why)) if why.contains("isn't the code")),
        "{answered:?}"
    );
    assert!(served.pairing_names().is_empty());

    // Still waiting: the right code approves it.
    let (status, reply) = served.answer(&id, json!({ "approve": true })).await;
    assert_eq!(status, 204, "{reply}");
    let (_, answer) = served.wait(&id, verifier).await;
    assert_eq!(answer["state"], "approved", "{answer}");
}

/// Waits on the request `id` at `url` as the holder of `verifier`, as its requester does: the
/// status and the reply.
async fn wait_on(url: String, id: String, verifier: &'static str) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(format!("{url}/connect/requests/{id}/wait"))
        .header("content-type", "application/json")
        .body(json!({ "verifier": verifier }).to_string())
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread")]
async fn asking_again_leaves_the_wrong_codes_typed_counted() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let verifier = "a-requester-that-keeps-asking-again";
    let id = served.ask("build box", verifier).await;
    approver.next().await;
    let wrong = not_the(&served.code_of(&id));
    for _ in 1..MAX_WRONG_CODES {
        let (status, reply) = served
            .answer(&id, json!({ "approve": true, "code": wrong }))
            .await;
        assert_eq!(status, 422, "{reply}");
    }

    // The requester, who needs no token, asks again: the newer wait replaces the older, which
    // answers at once, so both have reached the host.
    let url = served.url("");
    let mut first = tokio::spawn(wait_on(url.clone(), id.clone(), verifier));
    let mut second = tokio::spawn(wait_on(url, id.clone(), verifier));
    let (replaced, mut waiting) = tokio::select! {
        replaced = &mut first => (replaced.unwrap(), second),
        replaced = &mut second => (replaced.unwrap(), first),
    };
    assert_eq!(replaced.0, 404, "{:?}", replaced.1);
    let (status, reply) = served
        .answer(&id, json!({ "approve": true, "code": wrong }))
        .await;
    let answer = (&mut waiting).await.unwrap();

    assert_eq!(status, 409, "the fifth wrong code still denies: {reply}");
    assert_eq!(answer.1["state"], "denied", "{:?}", answer);
    assert!(served.pairing_names().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn too_many_wrong_codes_deny_the_request_and_connect_is_told_it_was_denied() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let (codes, running) = served.connect(Tool::Cursor, "build box");
    let code = shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap().to_owned();
    let wrong = not_the(&code);

    for attempt in 1..=MAX_WRONG_CODES {
        let (status, reply) = served
            .answer(&id, json!({ "approve": true, "code": wrong }))
            .await;
        if attempt < MAX_WRONG_CODES {
            assert_eq!(status, 422, "attempt {attempt}: {reply}");
        } else {
            assert_eq!(status, 409, "attempt {attempt}: {reply}");
            let refused: Value = serde_json::from_str(&reply).unwrap();
            assert_eq!(refused["error"], "denied", "{reply}");
        }
    }
    // Denied: the right code is too late.
    let (status, _) = served
        .answer(&id, json!({ "approve": true, "code": code }))
        .await;
    assert_eq!(status, 409);
    let error = running.await.unwrap().unwrap_err();
    let (event, dismissed) = approver.next().await;

    assert!(
        matches!(error, RemoteConnectError::Request(RequestError::Denied)),
        "{error:?}"
    );
    assert_eq!(event, "dismissed");
    assert_eq!(dismissed["id"], id.as_str());
    assert!(served.pairing_names().is_empty());
    assert!(!Tool::Cursor.config_path(&served.home()).exists());
    let denied = served.records(AuditAction::PairingRequest);
    assert_eq!(denied.len(), 1, "{denied:?}");
    assert_eq!(denied[0].outcome, AuditOutcome::Denied);
    assert_eq!(denied[0].approver.as_deref(), Some("laptop"));
    assert!(
        denied[0]
            .reason
            .as_deref()
            .unwrap_or_default()
            .contains("wrong"),
        "{:?}",
        denied[0].reason
    );
    let log = served.log_text();
    assert!(!holds_code(&log, &code), "{log}");
    assert!(!holds_code(&log, &wrong), "{log}");
}

/// What the Vault holds besides `Dev/GitHub` for the Unattended tests: `Dev/Inner/npm`, inside
/// a Group inside `Dev`; `Dev/Prod key`, marked Always ask; `Dev/Hidden token`, marked Hidden
/// from Agents; and `Private`, a Group marked Hidden from Agents, holding `Private/Bank`.
struct UnattendedVault {
    inner: GroupId,
    private: GroupId,
}

fn add_unattended_vault(served: &Served) -> UnattendedVault {
    let (made, saved) = served
        .host
        .edit(|workspace, vault| {
            let entry = |title: &str| EntryFields {
                title: title.to_owned(),
                password: SecretString::from(format!("{title}-value-0123")),
                ..EntryFields::default()
            };
            let inner = workspace.create_group(vault, served.dev, "Inner").unwrap();
            workspace.create_entry(vault, inner, &entry("npm")).unwrap();
            let prod = workspace
                .create_entry(vault, served.dev, &entry("Prod key"))
                .unwrap();
            workspace.set_always_ask(vault, prod, true).unwrap();
            let hidden = workspace
                .create_entry(vault, served.dev, &entry("Hidden token"))
                .unwrap();
            workspace
                .set_entry_hidden_from_agents(vault, hidden, true)
                .unwrap();
            let private = workspace
                .create_group(vault, served.root, "Private")
                .unwrap();
            workspace
                .create_entry(vault, private, &entry("Bank"))
                .unwrap();
            workspace
                .set_group_hidden_from_agents(vault, private, true)
                .unwrap();
            UnattendedVault { inner, private }
        })
        .unwrap();
    saved.unwrap();
    made
}

/// What the Agent with `token` got for `reference` used with `program`, through the host as
/// `serve` hands it an Agent's request, and whether keefast asked: a use that asks is denied by
/// the `laptop` Approver, which `approver` is the stream of.
async fn use_as(
    served: &Served,
    approver: &mut ApproverStream,
    token: &str,
    reference: &str,
    program: &str,
) -> (Option<Value>, Result<Vec<String>, AgentError>) {
    let host = Arc::clone(&served.host);
    let request = AgentRequest::UseSecrets(UseSecrets {
        references: vec![reference.to_owned()],
        command: vec![program.to_owned(), "--version".to_owned()],
    });
    let token = token.to_owned();
    let mut used = tokio::task::spawn_blocking(move || host.handle_agent(&token, request));
    let values = |reply: Result<AgentReply, AgentError>| {
        reply.map(|reply| {
            reply
                .into_values()
                .iter()
                .map(|value| value.value().to_owned())
                .collect()
        })
    };
    tokio::select! {
        biased;
        reply = &mut used => (None, values(reply.unwrap())),
        (event, asked) = approver.next() => {
            assert_eq!(event, "prompt", "{asked}");
            let id = asked["id"].as_str().unwrap();
            let response = reqwest::Client::new()
                .post(served.url(&format!("/approver/prompts/{id}")))
                .header("authorization", format!("Bearer {}", served.laptop))
                .header("content-type", "application/json")
                .body(json!({ "allow": false }).to_string())
                .send()
                .await
                .unwrap();
            assert!(response.status().is_success(), "{}", response.status());
            let (event, dismissed) = approver.next().await;
            assert_eq!((event.as_str(), &dismissed["id"]), ("dismissed", &asked["id"]));
            (Some(asked["prompt"].clone()), values(used.await.unwrap()))
        }
    }
}

/// Connects Cursor as "build box", approved by `laptop` with `answer` and the code it printed:
/// the new pairing and the token Cursor's config got.
async fn connect_approved_with(
    served: &Served,
    approver: &mut ApproverStream,
    answer: Value,
) -> (AgentPairing, String) {
    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap().to_owned();
    let (status, reply) = served.answer(&id, answer).await;
    assert_eq!(status, 204, "{reply}");
    running.await.unwrap().unwrap();
    let (event, _) = approver.next().await;
    assert_eq!(event, "dismissed");
    let pairing = served.pairing("build box").expect("the pairing is made");
    let token = bearer(&cursor_server(served.home.path()).unwrap());
    (pairing, token)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unattended_approval_covers_the_outermost_groups_of_the_whole_scope_and_shells_ask() {
    let served = Served::start(TIMEOUT).await;
    let vault = add_unattended_vault(&served);
    let mut approver = served.approver_stream().await;

    // The Approver is told which Groups are hidden, and choosing one is refused, as `pairing
    // add` refuses it; the request waits on.
    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap().to_owned();
    assert_eq!(
        offered["request"]["hidden_groups"],
        json!([vault.private.to_hex()]),
        "{offered}"
    );
    let (status, reply) = served
        .answer(
            &id,
            json!({
                "approve": true,
                "scope": [served.dev.to_hex(), vault.private.to_hex()],
                "unattended": true,
            }),
        )
        .await;
    assert_eq!(status, 422, "{reply}");
    assert!(reply.contains("Private is Hidden from Agents"), "{reply}");
    let (status, reply) = served
        .answer(
            &id,
            json!({
                "approve": true,
                "scope": [served.dev.to_hex(), vault.inner.to_hex()],
                "unattended": true,
            }),
        )
        .await;
    assert_eq!(status, 204, "{reply}");
    running.await.unwrap().unwrap();
    let (event, _) = approver.next().await;
    assert_eq!(event, "dismissed");
    let pairing = served.pairing("build box").expect("the pairing is made");
    let token = bearer(&cursor_server(served.home.path()).unwrap());

    // On its own subgroup and Dev, not on Dev/Inner inside it; the shells box as it was left.
    assert_eq!(pairing.scope(), &[served.dev, vault.inner]);
    let unattended = |group| StandingApproval {
        group,
        ends_at: None,
        shells: false,
    };
    assert_eq!(
        standing_by_group(&served, &pairing),
        by_group(vec![unattended(pairing.group()), unattended(served.dev)])
    );
    let settings = served.host.agent_settings().unwrap();
    let expected = served
        .host
        .with_vault(|workspace, vault| {
            let open = workspace.readable_vault(vault).unwrap();
            keefast_agent::unattended_scope(open.vault(), &settings, &pairing)
        })
        .unwrap();
    assert_eq!(
        by_group(expected.into_iter().map(unattended).collect()),
        standing_by_group(&served, &pairing),
        "the pairing gets exactly what unattended_scope gives"
    );

    // Its own subgroup's Entries and Dev's, below it too, are used without asking.
    served
        .host
        .edit(|workspace, vault| {
            let fields = EntryFields {
                title: "own".to_owned(),
                password: SecretString::from("own-value-0123"),
                ..EntryFields::default()
            };
            workspace
                .create_entry(vault, pairing.group(), &fields)
                .unwrap();
        })
        .unwrap()
        .1
        .unwrap();
    for (reference, value) in [
        ("Agents/build box/own#password", "own-value-0123"),
        ("Dev/GitHub#password", "ghp_dev-secret-value-0123"),
        ("Dev/Inner/npm#password", "npm-value-0123"),
    ] {
        let (asked, got) = use_as(&served, &mut approver, &token, reference, "gh").await;
        assert_eq!(asked, None, "{reference}");
        assert_eq!(got, Ok(vec![value.to_owned()]), "{reference}");
    }
    // A program keefast newly lists as running any program asks, the shells box unticked.
    let (asked, got) = use_as(
        &served,
        &mut approver,
        &token,
        "Dev/GitHub#password",
        "cargo",
    )
    .await;
    let asked = asked.expect("cargo asks");
    assert_eq!(asked["program"], "cargo");
    assert_eq!(asked["can_remember"], false);
    assert!(matches!(got, Err(AgentError::Denied { .. })), "{got:?}");
    // An Always ask Entry asks.
    let (asked, got) = use_as(
        &served,
        &mut approver,
        &token,
        "Dev/Prod key#password",
        "gh",
    )
    .await;
    assert_eq!(asked.expect("Always ask asks")["always_ask"], true);
    assert!(matches!(got, Err(AgentError::Denied { .. })), "{got:?}");
    // A hidden Entry, and a hidden Group's, are unknown to it, and nothing asks.
    for reference in ["Dev/Hidden token#password", "Private/Bank#password"] {
        let (asked, got) = use_as(&served, &mut approver, &token, reference, "gh").await;
        assert_eq!(asked, None, "{reference}");
        assert_eq!(
            got,
            Err(AgentError::UnknownReference(reference.to_owned())),
            "{reference}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unattended_approval_gives_none_on_a_hidden_own_subgroup_and_shells_ticked_let_cargo_through()
 {
    let served = Served::start(TIMEOUT).await;
    add_unattended_vault(&served);
    let agents = served.host.agent_settings().unwrap().agent_group().unwrap();
    served
        .host
        .edit(|workspace, vault| {
            workspace
                .set_group_hidden_from_agents(vault, agents, true)
                .unwrap();
        })
        .unwrap()
        .1
        .unwrap();
    let mut approver = served.approver_stream().await;

    let (pairing, token) = connect_approved_with(
        &served,
        &mut approver,
        json!({
            "approve": true,
            "scope": [served.dev.to_hex()],
            "unattended": true,
            "shells": true,
        }),
    )
    .await;

    // Its own subgroup is hidden with the Agent group: no Standing approval goes there.
    assert_eq!(
        standing(&served, &pairing),
        vec![StandingApproval {
            group: served.dev,
            ends_at: None,
            shells: true,
        }]
    );
    let (asked, got) = use_as(
        &served,
        &mut approver,
        &token,
        "Dev/GitHub#password",
        "cargo",
    )
    .await;
    assert_eq!(asked, None);
    assert_eq!(got, Ok(vec!["ghp_dev-secret-value-0123".to_owned()]));
    let (asked, got) = use_as(
        &served,
        &mut approver,
        &token,
        "Dev/Prod key#password",
        "cargo",
    )
    .await;
    assert_eq!(asked.expect("Always ask still asks")["always_ask"], true);
    assert!(matches!(got, Err(AgentError::Denied { .. })), "{got:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approval_with_a_scope_and_unattended_makes_that_pairing_and_the_tool_gets_its_config() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;

    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap().to_owned();
    let answered = served
        .answer(
            &id,
            json!({
                "approve": true,
                "scope": [served.dev.to_hex()],
                "unattended": true,
                "shells": true,
            }),
        )
        .await;
    let connected = running.await.unwrap().unwrap();
    let dismissed = approver.next().await;

    assert_eq!(answered.0, 204, "{}", answered.1);
    assert_eq!(connected.pairing, "build box");
    assert_eq!(connected.replaced, None);
    let pairing = served.pairing("build box").expect("the pairing is made");
    assert_eq!(pairing.scope(), &[served.dev]);
    assert!(
        !pairing.can_create(),
        "Connect never lets a pairing create Entries"
    );
    // Unattended covers the whole Pairing scope, its own subgroup too (`unattended_scope`).
    assert_eq!(
        standing_by_group(&served, &pairing),
        by_group(vec![
            StandingApproval {
                group: pairing.group(),
                ends_at: None,
                shells: true,
            },
            StandingApproval {
                group: served.dev,
                ends_at: None,
                shells: true,
            },
        ])
    );
    let server = cursor_server(served.home.path()).expect("Cursor's config has keefast");
    assert_eq!(server["url"], served.url("/mcp"));
    let token = bearer(&server);
    let settings = served.host.agent_settings().unwrap();
    assert_eq!(
        settings.pairing_with_token(&token).map(AgentPairing::name),
        Some("build box")
    );
    assert_eq!(
        dismissed,
        (
            "dismissed".to_owned(),
            json!({ "event": "dismissed", "id": id })
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_default_answer_reaches_its_own_subgroup_only_and_asks_for_every_use() {
    let served = Served::start(TIMEOUT).await;
    // A pairing is called Cursor already: the new one is named beside it.
    let made = served.host.edit(|workspace, vault| {
        workspace
            .create_agent_pairing(vault, "Cursor", Vec::new(), false)
            .unwrap()
    });
    assert!(made.unwrap().1.is_ok());
    let mut approver = served.approver_stream().await;

    let (codes, running) = served.connect(Tool::Cursor, "");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap();
    served.answer(id, json!({ "approve": true })).await;
    let connected = running.await.unwrap().unwrap();

    assert_eq!(offered["request"]["name"], "Cursor");
    assert_eq!(connected.pairing, "Cursor 2");
    let pairing = served.pairing("Cursor 2").unwrap();
    assert!(pairing.scope().is_empty(), "{:?}", pairing.scope());
    assert!(standing(&served, &pairing).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn unattended_without_a_scope_puts_its_standing_approval_on_the_own_subgroup_without_shells()
{
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;

    let (codes, running) = served.connect(Tool::Codex, "ci");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap();
    served
        .answer(id, json!({ "approve": true, "unattended": true }))
        .await;
    running.await.unwrap().unwrap();

    let pairing = served.pairing("ci").unwrap();
    assert_eq!(
        standing(&served, &pairing),
        vec![StandingApproval {
            group: pairing.group(),
            ends_at: None,
            shells: false,
        }]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_token_is_handed_over_once_to_the_requester_and_paired_only_once_it_confirms() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let verifier = "the-requesters-own-verifier-never-shown-0123456789";

    let (status, reply) = served
        .post(
            "/connect/requests",
            json!({
                "tool": "codex",
                "name": "laptop shell",
                "challenge": challenge_of(verifier),
                // What a requester might add to widen what it gets: never read.
                "scope": [served.root.to_hex()],
                "unattended": true,
                "shells": true,
                "can_create": true,
            }),
        )
        .await;
    assert_eq!(status, 201, "{reply}");
    let begun: Value = serde_json::from_str(&reply).unwrap();
    let id = begun["id"].as_str().unwrap().to_owned();
    let (_, offered) = approver.next().await;
    served
        .answer(&id, json!({ "approve": true, "code": begun["code"] }))
        .await;
    let stranger = served.wait(&id, "somebody-elses-guess").await;
    let first = served.wait(&id, verifier).await;
    let second = served.wait(&id, verifier).await;
    let token = first.1["token"].as_str().unwrap().to_owned();
    let before_confirming = served.pairing("laptop shell");
    let stranger_confirms = served.confirm(&id, "somebody-elses-guess", &token).await;
    let without_the_token = served.confirm(&id, verifier, "kfa_not-the-token").await;
    let confirmed = served.confirm(&id, verifier, &token).await;
    let again = served.confirm(&id, verifier, &token).await;

    assert!(offered["request"].get("code").is_none(), "{offered}");
    assert_eq!(stranger.0, 404, "{}", stranger.1);
    assert!(stranger.1.get("token").is_none());
    assert_eq!(first.0, 200, "{}", first.1);
    assert_eq!(first.1["state"], "approved");
    assert_eq!(first.1["pairing"], "laptop shell");
    assert!(token.starts_with("kfa_"));
    assert_eq!(second.0, 404, "{}", second.1);
    assert_eq!(second.1, json!({ "state": "gone" }));
    assert!(
        before_confirming.is_none(),
        "nothing is in the Vault before the requester confirms"
    );
    assert_eq!(stranger_confirms.0, 404, "{}", stranger_confirms.1);
    assert_eq!(without_the_token.0, 404, "{}", without_the_token.1);
    assert_eq!(confirmed.0, 200, "{}", confirmed.1);
    assert_eq!(confirmed.1, json!({ "pairing": "laptop shell" }));
    assert_eq!(again, confirmed, "a confirmation is safe to repeat");
    assert_eq!(
        served
            .pairing_names()
            .iter()
            .filter(|name| *name == "laptop shell")
            .count(),
        1
    );
    let pairing = served.pairing("laptop shell").unwrap();
    assert!(pairing.scope().is_empty());
    assert!(!pairing.can_create());
    assert!(standing(&served, &pairing).is_empty());
    let settings = served.host.agent_settings().unwrap();
    assert_eq!(
        settings.pairing_with_token(&token).map(AgentPairing::id),
        Some(pairing.id())
    );
    assert!(
        !served.log_text().contains(&token),
        "the audit log never holds the token"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_requester_that_takes_the_token_and_never_confirms_leaves_no_pairing() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let before = served.pairing_names();

    // Approved, and nobody ever waits: nothing is made.
    let idle = served.ask("idle", "the-idle-requesters-verifier").await;
    approver.next().await;
    served.answer(&idle, json!({ "approve": true })).await;
    // Approved and handed over, then the requester is killed before it confirms.
    let killed = served.ask("killed", "the-killed-requesters-verifier").await;
    loop {
        let (event, offered) = approver.next().await;
        if event == "pairing_request" && offered["id"] == killed.as_str() {
            break;
        }
    }
    served.answer(&killed, json!({ "approve": true })).await;
    let handed = served.wait(&killed, "the-killed-requesters-verifier").await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    assert_eq!(handed.1["state"], "approved", "{}", handed.1);
    let token = handed.1["token"].as_str().unwrap();
    assert_eq!(served.pairing_names(), before);
    let settings = served.host.agent_settings().unwrap();
    assert!(settings.pairing_with_token(token).is_none());
    assert!(served.records(AuditAction::Pair).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wait_whose_requester_left_takes_the_token_with_it_and_nothing_is_paired() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let verifier = "a-requester-whose-connection-drops";
    let id = served.ask("dropped", verifier).await;
    approver.next().await;

    // The requester sends its wait, then leaves: the host's wait goes on, and the approval
    // lands on it. The test reads what the host wrote back, only to know it is done.
    let left = served.url(&format!("/connect/requests/{id}/wait"));
    let body = json!({ "verifier": verifier }).to_string();
    let mut stream = tokio::task::spawn_blocking(move || {
        use std::io::Write;
        let address = left
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap()
            .to_owned();
        let mut stream = std::net::TcpStream::connect(&address).unwrap();
        write!(
            stream,
            "POST /connect/requests/{id}/wait HTTP/1.1\r\nHost: {address}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len(),
            id = left.rsplit('/').nth(1).unwrap(),
        )
        .unwrap();
        stream
    })
    .await
    .unwrap();
    served.answer(&id, json!({ "approve": true })).await;
    let carried = tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    })
    .await
    .unwrap();
    assert!(carried.contains("\"approved\""), "{carried}");
    let asked_again = served.wait(&id, verifier).await;
    let confirmed_blind = served
        .confirm(&id, verifier, "kfa_a-guess-at-the-token")
        .await;

    assert_eq!(asked_again.0, 404, "{}", asked_again.1);
    assert_eq!(confirmed_blind.0, 404, "{}", confirmed_blind.1);
    assert!(served.pairing("dropped").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_wait_for_a_request_replaces_an_older_one() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let verifier = "a-requester-asking-again";
    let id = served.ask("twice", verifier).await;
    approver.next().await;
    let waiting = |url: String| async move {
        let response = reqwest::Client::new()
            .post(url)
            .header("content-type", "application/json")
            .body(json!({ "verifier": verifier }).to_string())
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        (
            status,
            response.json::<Value>().await.unwrap(),
            Instant::now(),
        )
    };

    // Two waits at once: whichever the host took second replaces the other, which ends at once,
    // before anything is answered; the one left gets the token.
    let mut first = tokio::spawn(waiting(served.url(&format!("/connect/requests/{id}/wait"))));
    let mut second = tokio::spawn(waiting(served.url(&format!("/connect/requests/{id}/wait"))));
    let (replaced, left) = tokio::select! {
        ended = &mut first => (ended.unwrap(), second),
        ended = &mut second => (ended.unwrap(), first),
    };
    let (replaced_status, _, replaced_ended) = replaced;
    let approved_at = Instant::now();
    served.answer(&id, json!({ "approve": true })).await;
    let (left_status, left_state, _) = left.await.unwrap();

    assert_eq!(replaced_status, 404);
    assert!(
        replaced_ended <= approved_at,
        "the replaced wait ended at once"
    );
    assert_eq!(left_status, 200, "{left_state}");
    assert_eq!(left_state["state"], "approved");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_restarted_between_approval_and_hand_over_has_no_pairing_for_the_request() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let id = served
        .ask("restarted", "a-requester-across-a-restart")
        .await;
    approver.next().await;
    served.answer(&id, json!({ "approve": true })).await;

    let restarted = start_host(&served.file, TIMEOUT, true, None).await;
    let pairings = restarted.agent_settings().unwrap().pairings().len();
    let asked_after = Arc::clone(&restarted);
    let waited = tokio::task::spawn_blocking(move || {
        asked_after.wait_pairing_request(&id, "a-requester-across-a-restart", Duration::ZERO)
    })
    .await
    .unwrap();

    assert!(pairing_on(&restarted, "restarted").is_none());
    assert_eq!(pairings, served.pairing_names().len());
    assert_eq!(
        serde_json::to_value(waited).unwrap(),
        json!({ "state": "gone" })
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_vault_locked_before_the_requester_confirms_leaves_no_pairing_and_no_server_in_the_config()
 {
    let served = Served::start(TIMEOUT).await;
    let _approver = served.approver_stream().await;
    let host = Arc::clone(&served.host);

    // Approved, then the host is locked before the requester takes the token and confirms.
    let (codes, running) = served.connect_then(Tool::Cursor, "locked out", move |_, id, code| {
        approve_on(&host, id, code);
        host.lock().unwrap();
    });
    shown_code(codes).await;
    let outcome = running.await.unwrap();
    let unlocking = Arc::clone(&served.host);
    tokio::task::spawn_blocking(move || {
        unlocking.unlock(UnlockSecrets::password(PASSWORD)).unwrap()
    })
    .await
    .unwrap();

    let error = outcome.unwrap_err();
    let RemoteConnectError::Unconfirmed {
        error, put_back, ..
    } = &error
    else {
        panic!("expected the confirmation to be refused, got {error:?}");
    };
    assert!(error.contains("locked"), "{error}");
    assert_eq!(put_back, &PutBack::Removed);
    assert!(cursor_server(served.home.path()).is_none());
    assert!(served.pairing("locked out").is_none());
    assert!(served.records(AuditAction::Pair).is_empty());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_pairing_that_cant_be_saved_at_confirmation_is_taken_back_and_the_config_undone() {
    use std::os::unix::fs::PermissionsExt;

    let served = Served::start(TIMEOUT).await;
    let _approver = served.approver_stream().await;
    let host = Arc::clone(&served.host);
    let vault_file = served.file.path.clone();
    let vault_dir = vault_file.parent().unwrap().to_owned();
    let (locked_file, locked_dir) = (vault_file.clone(), vault_dir.clone());

    // Approved, then the Vault file stops taking saves.
    let (codes, running) = served.connect_then(Tool::Cursor, "unsaved", move |_, id, code| {
        approve_on(&host, id, code);
        std::fs::set_permissions(&locked_file, std::fs::Permissions::from_mode(0o444)).unwrap();
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    });
    shown_code(codes).await;
    let outcome = running.await.unwrap();
    std::fs::set_permissions(&vault_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&vault_file, std::fs::Permissions::from_mode(0o644)).unwrap();

    let error = outcome.unwrap_err();
    let RemoteConnectError::Unconfirmed { put_back, .. } = &error else {
        panic!("expected the confirmation to fail, got {error:?}");
    };
    assert_eq!(put_back, &PutBack::Removed);
    assert!(cursor_server(served.home.path()).is_none());
    assert!(
        served.pairing("unsaved").is_none(),
        "a pairing its requester was told failed isn't kept for a later save"
    );
    // A later save keeps nothing of it either.
    let saved = served.host.edit(|workspace, vault| {
        workspace
            .create_agent_pairing(vault, "later", Vec::new(), false)
            .unwrap()
    });
    assert!(saved.unwrap().1.is_ok());
    let restarted = start_host(&served.file, TIMEOUT, true, None).await;
    assert!(pairing_on(&restarted, "unsaved").is_none());
    assert!(pairing_on(&restarted, "later").is_some());
    // What is left of it, as the docs say: its empty subgroup, and its record marked revoked,
    // which no token opens.
    let left = restarted
        .edit(|workspace, vault| {
            let open = workspace.readable_vault(vault).unwrap();
            let settings = keefast_agent::AgentSettings::of(open.vault());
            let agents = open.vault().group(settings.agent_group().unwrap()).unwrap();
            agents
                .groups()
                .iter()
                .find(|group| group.name() == "unsaved")
                .map(|group| group.entries().len())
        })
        .unwrap()
        .0;
    assert_eq!(left, Some(0));
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_config_that_cant_be_written_once_approved_is_never_confirmed_so_nothing_is_paired() {
    use std::os::unix::fs::PermissionsExt;

    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let cursor_dir = served.home.path().join(".cursor");
    std::fs::create_dir_all(&cursor_dir).unwrap();
    let locked_dir = cursor_dir.clone();

    // Once it asked, the tool's directory stops taking new files.
    let (codes, running) = served.connect_then(Tool::Cursor, "build box", move |_, _, _| {
        std::fs::set_permissions(&locked_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    });
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    served
        .answer(offered["id"].as_str().unwrap(), json!({ "approve": true }))
        .await;
    let outcome = running.await.unwrap();
    std::fs::set_permissions(&cursor_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

    let error = outcome.unwrap_err();
    assert!(
        matches!(error, RemoteConnectError::Write(_)),
        "expected the write to fail, got {error:?}"
    );
    assert!(served.pairing("build box").is_none());
    assert!(served.records(AuditAction::Pair).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn two_approvers_answering_at_once_make_one_pairing_and_the_second_finds_it_answered() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let verifier = "a-requester-approved-twice";
    let id = served.ask("raced", verifier).await;
    approver.next().await;

    let (one, two) = tokio::join!(
        served.answer(&id, json!({ "approve": true, "name": "one" })),
        served.answer(&id, json!({ "approve": true, "name": "two" })),
    );
    let handed = served.wait(&id, verifier).await;
    let token = handed.1["token"].as_str().unwrap().to_owned();
    let confirmed = served.confirm(&id, verifier, &token).await;

    let mut statuses = [one.0, two.0];
    statuses.sort_unstable();
    assert_eq!(statuses, [204, 409], "{one:?} {two:?}");
    let won = if one.0 == 204 { "one" } else { "two" };
    assert_eq!(confirmed.1["pairing"], won);
    let names = served.pairing_names();
    assert_eq!(
        names
            .iter()
            .filter(|name| *name == "one" || *name == "two")
            .count(),
        1,
        "{names:?}"
    );
    assert_eq!(
        served
            .records(AuditAction::PairingRequest)
            .iter()
            .filter(|record| record.outcome == AuditOutcome::Allowed)
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_request_fails_clearly_and_writes_nothing() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let before = served.pairing_names();

    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    served
        .answer(offered["id"].as_str().unwrap(), json!({ "approve": false }))
        .await;
    let outcome = running.await.unwrap();

    let error = outcome.unwrap_err();
    assert!(
        matches!(error, RemoteConnectError::Request(RequestError::Denied)),
        "{error:?}"
    );
    assert!(error.to_string().contains("denied"), "{error}");
    assert!(cursor_server(served.home.path()).is_none());
    assert!(!Tool::Cursor.config_path(&served.home()).exists());
    assert_eq!(served.pairing_names(), before);
    let answered = served.records(AuditAction::PairingRequest);
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0].outcome, AuditOutcome::Denied);
    assert_eq!(answered[0].approver.as_deref(), Some("laptop"));
    assert_eq!(answered[0].pairing, "build box");
    assert!(served.records(AuditAction::Pair).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_nobody_answers_expires_at_the_approver_timeout_and_writes_nothing() {
    let served = Served::start(Duration::from_secs(3)).await;
    let mut approver = served.approver_stream().await;
    let before = served.pairing_names();

    let started = Instant::now();
    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let outcome = running.await.unwrap();
    let dismissed = approver.next().await;
    // Answering it now is too late, and makes nothing.
    let late = served
        .answer(offered["id"].as_str().unwrap(), json!({ "approve": true }))
        .await;

    let error = outcome.unwrap_err();
    assert!(
        matches!(error, RemoteConnectError::Request(RequestError::Expired)),
        "{error:?}"
    );
    assert!(error.to_string().contains("in time"), "{error}");
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
    assert!(!Tool::Cursor.config_path(&served.home()).exists());
    assert_eq!(dismissed.0, "dismissed");
    assert_eq!(dismissed.1["id"], offered["id"]);
    assert_eq!(late.0, 409, "{}", late.1);
    assert_eq!(served.pairing_names(), before);
    let counted = served.records(AuditAction::PairingRequest);
    assert_eq!(counted.len(), 1);
    assert_eq!(counted[0].outcome, AuditOutcome::Denied);
    assert_eq!(counted[0].approver, None);
    assert!(
        counted[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("1 pairing request refused or left unanswered"),
        "{:?}",
        counted[0].reason
    );
}

/// What the host at `url` answers a POST that says its JSON body has `length` bytes, of which only
/// the first 5000 are sent: more than any request may have, and few enough that the host reads
/// them all, so that its answer isn't lost to a reset, as it is when it closes with a body unread.
async fn refused_part_way(url: &str, length: usize) -> String {
    use std::io::{Read, Write};

    let address = url
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap()
        .to_owned();
    let path = format!("/{}", url.splitn(4, '/').nth(3).unwrap_or_default());
    tokio::task::spawn_blocking(move || {
        let mut stream = std::net::TcpStream::connect(&address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\n\
             Content-Length: {length}\r\n\r\n{}",
            "x".repeat(5000)
        )
        .unwrap();
        let mut answer = Vec::new();
        let mut chunk = [0u8; 1024];
        // Up to the end of the head: the status line is what is asserted.
        while !answer.windows(4).any(|end| end == b"\r\n\r\n") {
            let read = stream.read(&mut chunk).unwrap();
            if read == 0 {
                break;
            }
            answer.extend_from_slice(&chunk[..read]);
        }
        String::from_utf8_lossy(&answer).into_owned()
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn refused_and_unanswered_requests_grow_the_audit_log_by_one_record_however_many_there_are() {
    let served = Served::start(Duration::from_secs(1)).await;
    let ask = |from: String| {
        let url = served.url("/connect/requests");
        async move {
            reqwest::Client::new()
                .post(url)
                .header("content-type", "application/json")
                // The host is on loopback, as behind `tailscale serve`: it believes the proxy.
                .header("x-forwarded-for", from)
                .body(
                    json!({ "tool": "cursor", "name": "flood", "challenge": challenge_of("v") })
                        .to_string(),
                )
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };

    // With no Approver online, each is refused at once.
    for n in 0..40 {
        assert_eq!(ask(format!("100.64.1.{n}")).await, 503);
    }
    let after_refusals = served.log_text().len();
    // With one, they wait, too many are refused, and the rest expire unanswered.
    let _approver = served.approver_stream().await;
    for round in 0..3 {
        for n in 0..6 {
            let status = ask(format!("100.64.2.{}", round * 10 + n)).await;
            assert!(status == 201 || status == 429, "{status}");
        }
        tokio::time::sleep(Duration::from_millis(1200)).await;
    }
    ask("100.64.3.1".to_owned()).await;
    // A body far too large is refused before it is read: answered once past the limit, long
    // before the 1.9 MB it says it has.
    let huge = refused_part_way(&served.url("/connect/requests"), 1_900_000).await;

    assert!(huge.starts_with("HTTP/1.1 413"), "{huge}");
    let counted = served.records(AuditAction::PairingRequest);
    assert_eq!(counted.len(), 1, "{counted:?}");
    assert!(after_refusals > 0);
    assert_eq!(served.log_text().len(), after_refusals);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_keefast_cant_read_is_refused_without_repeating_what_it_said() {
    let served = Served::start(TIMEOUT).await;
    let _approver = served.approver_stream().await;
    let marker = "zq-unique-marker-zq";
    let plain = |content_type: Option<&'static str>| {
        let url = served.url("/connect/requests");
        async move {
            let mut request = reqwest::Client::new().post(url);
            if let Some(content_type) = content_type {
                request = request.header("content-type", content_type);
            }
            request
                .body(json!({ "tool": "cursor", "challenge": challenge_of("v") }).to_string())
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };

    let not_json = plain(Some("text/plain")).await;
    let no_type = plain(None).await;
    let bad_challenge = served
        .post(
            "/connect/requests",
            json!({ "tool": "cursor", "challenge": format!("{marker}-not-a-sha-256") }),
        )
        .await;
    let short_challenge = served
        .post(
            "/connect/requests",
            json!({ "tool": "cursor", "challenge": "abc" }),
        )
        .await;
    let bad_tool = served
        .post(
            "/connect/requests",
            json!({ "tool": format!("<b>{marker}</b>"), "challenge": challenge_of("v") }),
        )
        .await;

    assert_eq!(not_json, 415);
    assert_eq!(no_type, 415);
    assert_eq!(bad_challenge.0, 400, "{}", bad_challenge.1);
    assert_eq!(short_challenge.0, 400, "{}", short_challenge.1);
    assert_eq!(bad_tool.0, 400, "{}", bad_tool.1);
    for (_, reply) in [&bad_challenge, &bad_tool] {
        assert!(!reply.contains(marker), "{reply}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn names_are_cut_short_and_stripped_of_hidden_characters_before_anyone_sees_them() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let verifier = "a-requester-with-a-tricky-name";
    // Right-to-left override, zero-width space, an isolate, a newline, then far too much.
    let claimed = format!(
        "inv\u{202E}fdp.exe\u{200B}\u{2066}\nline{}",
        "x".repeat(300)
    );

    let (status, reply) = served
        .post(
            "/connect/requests",
            json!({ "tool": "cursor", "name": claimed, "challenge": challenge_of(verifier) }),
        )
        .await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap().to_owned();
    let begun: Value = serde_json::from_str(&reply).unwrap();
    served
        .answer(
            &id,
            json!({
                "approve": true,
                "code": begun["code"],
                "name": "\u{200F}ops\u{2068} box\u{FEFF}",
            }),
        )
        .await;
    let handed = served.wait(&id, verifier).await;
    let token = handed.1["token"].as_str().unwrap().to_owned();
    served.confirm(&id, verifier, &token).await;

    assert_eq!(status, 201);
    assert!(
        !reply.contains("inv"),
        "the answer never repeats the name: {reply}"
    );
    let shown = offered["request"]["name"].as_str().unwrap();
    assert!(shown.starts_with("invfdp.exe line"), "{shown:?}");
    assert_eq!(shown.chars().count(), 64, "{shown:?}");
    assert!(
        served.pairing("ops box").is_some(),
        "{:?}",
        served.pairing_names()
    );
    assert!(!served.log_text().contains('\u{202E}'));
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_approver_online_connect_fails_at_once_and_writes_nothing() {
    let served = Served::start(TIMEOUT).await;

    let started = Instant::now();
    let (_, running) = served.connect(Tool::Cursor, "build box");
    let outcome = running.await.unwrap();

    let error = outcome.unwrap_err();
    assert!(
        matches!(
            error,
            RemoteConnectError::Request(RequestError::Refused {
                refusal: Refusal::NoApprover,
                ..
            })
        ),
        "{error:?}"
    );
    assert!(error.to_string().contains("no Approver"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!Tool::Cursor.config_path(&served.home()).exists());
    let counted = served.records(AuditAction::PairingRequest);
    assert_eq!(counted.len(), 1);
    assert_eq!(counted[0].outcome, AuditOutcome::Denied);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_host_refuses_a_request_at_once() {
    let served = Served::start(TIMEOUT).await;
    let _approver = served.approver_stream().await;
    let locking = Arc::clone(&served.host);
    tokio::task::spawn_blocking(move || locking.lock().unwrap())
        .await
        .unwrap();

    let (_, running) = served.connect(Tool::Cursor, "build box");
    let error = running.await.unwrap().unwrap_err();

    assert!(
        matches!(
            error,
            RemoteConnectError::Request(RequestError::Refused {
                refusal: Refusal::Locked,
                ..
            })
        ),
        "{error:?}"
    );
    assert!(!Tool::Cursor.config_path(&served.home()).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approvers_answer_to_a_locked_host_says_it_is_locked() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let id = served
        .ask("while locked", "a-requester-on-a-locked-host")
        .await;
    approver.next().await;
    let locking = Arc::clone(&served.host);
    tokio::task::spawn_blocking(move || locking.lock().unwrap())
        .await
        .unwrap();

    let laptop = served.laptop_host();
    let code = served.code_of(&id);
    let answered = tokio::task::spawn_blocking(move || {
        answer_pairing_request(
            &laptop,
            &id,
            &PairingRequestAnswer {
                approve: true,
                code,
                ..PairingRequestAnswer::default()
            },
        )
    })
    .await
    .unwrap();

    let Err(PairingRequestAnswerError::Answer(AnswerPromptError::Failed(why))) = &answered else {
        panic!("expected the host to say why, got {answered:?}");
    };
    assert!(why.contains("locked"), "{why}");
    assert!(!answered.unwrap_err().to_string().contains("reached"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_started_without_pairing_requests_answers_as_if_it_had_none() {
    let served = Served::start_with(TIMEOUT, false).await;
    let _approver = served.approver_stream().await;

    let asked = served
        .post(
            "/connect/requests",
            json!({ "tool": "cursor", "challenge": challenge_of("v") }),
        )
        .await;
    let answered = served.answer("any", json!({ "approve": true })).await;
    let (_, running) = served.connect(Tool::Cursor, "build box");
    let error = running.await.unwrap().unwrap_err();

    assert_eq!(asked.0, 404);
    assert_eq!(answered.0, 404);
    assert!(
        matches!(
            error,
            RemoteConnectError::Request(RequestError::Refused {
                refusal: Refusal::NotTaken,
                ..
            })
        ),
        "{error:?}"
    );
    assert!(
        error.to_string().contains("doesn't take pairing requests"),
        "{error}"
    );
    assert!(served.records(AuditAction::PairingRequest).is_empty());
}

/// A server on loopback answering every request with `answer`, telling `hits` of each: its URL.
fn answering_server(answer: String, hits: mpsc::Sender<()>) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let _ = hits.send(());
            stream
                .set_read_timeout(Some(Duration::from_millis(500)))
                .unwrap();
            let mut seen = Vec::new();
            let mut buffer = [0u8; 4096];
            while let Ok(read) = stream.read(&mut buffer) {
                if read == 0 {
                    break;
                }
                seen.extend_from_slice(&buffer[..read]);
                let text = String::from_utf8_lossy(&seen);
                if let Some(end) = text.find("\r\n\r\n") {
                    let length = text[..end]
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().ok())?
                        })
                        .unwrap_or(0);
                    if seen.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            let _ = stream.write_all(answer.as_bytes());
        }
    });
    url
}

#[test]
fn connect_follows_no_redirect() {
    for status in [
        "301 Moved Permanently",
        "302 Found",
        "303 See Other",
        "307 Temporary Redirect",
    ] {
        let (hit, hits) = mpsc::channel();
        let elsewhere = answering_server(
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned(),
            hit,
        );
        let (redirected, _) = mpsc::channel();
        // Something between the requester and the host sends it elsewhere.
        let redirector = answering_server(
            format!(
                "HTTP/1.1 {status}\r\nLocation: {elsewhere}/connect/requests\r\n\
                 Content-Length: 0\r\nConnection: close\r\n\r\n"
            ),
            redirected,
        );
        let home = tempfile::tempdir().unwrap();
        let remote = RemoteHost::at(&redirector).unwrap();

        let outcome = connect_tool(
            &Home::at(home.path()),
            Tool::Cursor,
            &remote,
            None,
            "",
            &mut |_| {},
        );

        let error = outcome.unwrap_err();
        assert!(error.to_string().contains("redirect"), "{status}: {error}");
        assert!(hits.try_recv().is_err(), "{status} was followed");
        assert!(!Tool::Cursor.config_path(&Home::at(home.path())).exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_that_cant_reach_a_headless_host_is_refused_before_anything_is_asked() {
    let served = Served::start(TIMEOUT).await;
    let _approver = served.approver_stream().await;

    let (_, running) = served.connect(Tool::ClaudeDesktop, "desktop");
    let error = running.await.unwrap().unwrap_err();

    assert!(
        matches!(
            error,
            RemoteConnectError::Config(ConnectError::NoHeadlessHost(_))
        ),
        "{error:?}"
    );
    assert!(served.records(AuditAction::PairingRequest).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_config_connect_couldnt_change_is_refused_before_anything_is_asked() {
    let served = Served::start(TIMEOUT).await;
    let _approver = served.approver_stream().await;
    let text = r#"{"mcpServers": {"keefast": {"command": "a"}, "keefast": {"command": "b"}}}"#;
    let path = Tool::Cursor.config_path(&served.home());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();

    let (_, running) = served.connect(Tool::Cursor, "build box");
    let error = running.await.unwrap().unwrap_err();

    assert!(matches!(error, RemoteConnectError::Config(_)), "{error:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    assert!(served.records(AuditAction::PairingRequest).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn few_requests_wait_at_once_and_one_address_has_one() {
    let served = Served::start(TIMEOUT).await;
    let _approver = served.approver_stream().await;
    let ask = |from: &str| {
        let url = served.url("/connect/requests");
        let from = from.to_owned();
        async move {
            reqwest::Client::new()
                .post(url)
                .header("content-type", "application/json")
                // The host is on loopback, as behind `tailscale serve`: it believes the proxy.
                .header("x-forwarded-for", from)
                .body(json!({ "tool": "cursor", "challenge": challenge_of("v") }).to_string())
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };

    let first = ask("100.64.0.1").await;
    let again = ask("100.64.0.1").await;
    let others = [
        ask("100.64.0.2").await,
        ask("100.64.0.3").await,
        ask("100.64.0.4").await,
    ];
    let one_too_many = ask("100.64.0.5").await;

    assert_eq!(first, 201);
    assert_eq!(again, 429);
    assert_eq!(others, [201, 201, 201]);
    assert_eq!(one_too_many, 429);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_approver_cant_grant_a_group_the_vault_hasnt_and_the_request_waits_on() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;

    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap();
    let unknown = served
        .answer(
            id,
            json!({ "approve": true, "scope": ["00112233445566778899aabbccddeeff"] }),
        )
        .await;
    let then = served
        .answer(
            id,
            json!({ "approve": true, "scope": [served.dev.to_hex()] }),
        )
        .await;
    running.await.unwrap().unwrap();

    assert_eq!(unknown.0, 422, "{}", unknown.1);
    assert_eq!(then.0, 204, "{}", then.1);
    assert_eq!(served.pairing("build box").unwrap().scope(), &[served.dev]);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_paired_approver_answers_a_request() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;

    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap();
    let stranger = reqwest::Client::new()
        .post(served.url(&format!("/approver/pairing-requests/{id}")))
        .header("authorization", "Bearer kfapprover_not-a-paired-one")
        .body(json!({ "approve": true }).to_string())
        .send()
        .await
        .unwrap()
        .status();
    served.answer(id, json!({ "approve": false })).await;
    let _ = running.await.unwrap();

    assert_eq!(stranger, 401);
    assert!(served.pairing("build box").is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_approval_and_the_pairing_made_are_in_the_audit_log_without_the_token() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;

    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    served
        .answer(offered["id"].as_str().unwrap(), json!({ "approve": true }))
        .await;
    running.await.unwrap().unwrap();

    let records = served.host.audit_records(1000).unwrap();
    assert_eq!(records.len(), 2, "{records:?}");
    let asked = served.records(AuditAction::PairingRequest);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].outcome, AuditOutcome::Allowed);
    assert_eq!(asked[0].pairing, "build box");
    assert_eq!(asked[0].approver.as_deref(), Some("laptop"));
    assert_eq!(asked[0].tool.as_deref(), Some("cursor"));
    assert_eq!(asked[0].source.as_deref(), Some("127.0.0.1"));
    let paired = served.records(AuditAction::Pair);
    assert_eq!(paired.len(), 1);
    assert_eq!(paired[0].outcome, AuditOutcome::Allowed);
    assert_eq!(paired[0].approver.as_deref(), Some("laptop"));
    assert_eq!(
        paired[0].pairing_id,
        served.pairing("build box").unwrap().id().as_str()
    );
    let token = bearer(&cursor_server(served.home.path()).unwrap());
    assert!(!served.log_text().contains(&token));
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_add_on_the_host_itself_still_pairs_without_an_approver() {
    let served = Served::start(TIMEOUT).await;
    let host = Arc::clone(&served.host);

    let reply = tokio::task::spawn_blocking(move || {
        admin::handle(
            &host,
            AdminRequest::PairingCreate(PairingCreate {
                name: "ops".to_owned(),
                reads: vec!["Dev".to_owned()],
                can_create: false,
                agent_group: None,
                kind: Default::default(),
            }),
        )
    })
    .await
    .unwrap();

    let AdminReply::PairingCreated { token, .. } = reply else {
        panic!("expected a pairing, got {reply:?}");
    };
    let settings = served.host.agent_settings().unwrap();
    let pairing = settings.pairing_with_token(&token.0).unwrap();
    assert_eq!(pairing.name(), "ops");
    assert_eq!(pairing.scope(), &[served.dev]);
}

/// `keefast-agent connect`, as a process on a machine whose home directory is `home`, with no
/// keefast variables in its environment.
#[cfg(unix)]
fn connect_command(home: &Path, args: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_keefast-agent"));
    command
        .arg("connect")
        .args(args)
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"));
    command
}

/// Runs `keefast-agent connect` with `args`, approving its request as `laptop` with the
/// default answer: whether it succeeded, and what it printed and printed as errors.
#[cfg(unix)]
async fn connect_approved(
    served: &Served,
    approver: &mut ApproverStream,
    args: &[&str],
) -> (bool, String, String) {
    let mut child = connect_command(served.home.path(), args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let (code, printed) = printed_code(&mut child).await;
    let (_, offered) = approver.next().await;
    served
        .answer(
            offered["id"].as_str().unwrap(),
            json!({ "approve": true, "code": code }),
        )
        .await;
    // Its dismissal.
    approver.next().await;
    let output = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap())
        .await
        .unwrap();
    (
        output.status.success(),
        printed.iter().collect::<Vec<_>>().join("\n"),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// The code `keefast-agent connect`, run as `child`, printed on its first line, and the lines it
/// prints after, as they come.
#[cfg(unix)]
async fn printed_code(child: &mut std::process::Child) -> (String, mpsc::Receiver<String>) {
    use std::io::BufRead;

    let (lines, printed) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines() {
            let _ = lines.send(line.unwrap());
        }
    });
    tokio::task::spawn_blocking(move || {
        let line = printed.recv_timeout(Duration::from_secs(10)).unwrap();
        let code = line
            .strip_prefix("Code: ")
            .unwrap_or_else(|| panic!("the code first: {line}"))
            .to_owned();
        (code, printed)
    })
    .await
    .unwrap()
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_connect_command_shows_the_code_to_type_and_says_what_it_wrote_once_approved() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let mut child = connect_command(
        served.home.path(),
        &[
            "codex",
            "--host",
            &served.url("/mcp"),
            "--name",
            "ci runner",
        ],
    )
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .spawn()
    .unwrap();

    let (code, printed) = printed_code(&mut child).await;
    let (_, offered) = approver.next().await;
    served
        .answer(
            offered["id"].as_str().unwrap(),
            json!({ "approve": true, "code": code }),
        )
        .await;
    let output = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap())
        .await
        .unwrap();
    let rest: Vec<String> = printed.iter().collect();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(code.len(), 9, "{code}");
    let said = rest.join("\n");
    assert!(said.contains("Type this code into keefast"), "{said}");
    assert!(!said.contains("shows this"), "nothing to compare: {said}");
    assert!(said.contains("Connected Codex"), "{said}");
    assert!(said.contains("“ci runner”"), "{said}");
    assert!(!said.contains("kfa_"), "the token is never printed: {said}");
    let config = std::fs::read_to_string(served.home.path().join(".codex/config.toml")).unwrap();
    assert!(config.contains(&served.url("/mcp")), "{config}");
    assert!(served.pairing("ci runner").is_some());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn connecting_again_says_the_pairing_it_replaced_is_still_there_and_how_to_revoke_it() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let url = served.url("");
    let args = ["cursor", "--host", url.as_str()];

    let (first_ok, first, first_error) = connect_approved(&served, &mut approver, &args).await;
    let (second_ok, second, second_error) = connect_approved(&served, &mut approver, &args).await;

    assert!(first_ok, "{first_error}");
    assert!(second_ok, "{second_error}");
    assert!(!first.contains("still there"), "{first}");
    assert!(second.contains("“Cursor 2”"), "{second}");
    assert!(
        second.contains("“Cursor” on") && second.contains("still there beside “Cursor 2”"),
        "{second}"
    );
    assert!(second.contains("only in the backup"), "{second}");
    assert!(
        second.contains("keefast-agent pairing revoke \"Cursor\""),
        "{second}"
    );
    assert!(served.pairing("Cursor").is_some());
    assert!(served.pairing("Cursor 2").is_some());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_connect_command_exits_non_zero_and_says_why_when_denied() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let child = connect_command(served.home.path(), &["cursor", "--host", &served.url("")])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();

    let (_, offered) = approver.next().await;
    served
        .answer(offered["id"].as_str().unwrap(), json!({ "approve": false }))
        .await;
    let output = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap())
        .await
        .unwrap();

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("denied"), "{error}");
    assert!(error.contains("Nothing was written"), "{error}");
    assert!(!Tool::Cursor.config_path(&served.home()).exists());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_connect_command_says_when_a_host_takes_no_pairing_requests() {
    let served = Served::start_with(TIMEOUT, false).await;
    let home = served.home.path().to_owned();
    let url = served.url("");

    let output = tokio::task::spawn_blocking(move || {
        connect_command(&home, &["cursor", "--host", &url])
            .output()
            .unwrap()
    })
    .await
    .unwrap();

    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("doesn't take pairing requests"), "{error}");
    assert!(error.contains("pairing add"), "{error}");
}

#[cfg(unix)]
#[test]
fn the_connect_command_refuses_what_it_cant_do_before_asking_anything() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let output = connect_command(home.path(), args).output().unwrap();
        assert!(!output.status.success(), "{args:?}");
        String::from_utf8_lossy(&output.stderr).into_owned()
    };

    let no_tool = run(&["--host", "https://keefast.example.net"]);
    let unknown = run(&["notepad", "--host", "https://keefast.example.net"]);
    let no_host = run(&["cursor"]);
    let cleartext = run(&["cursor", "--host", "http://keefast.example.net"]);
    let desktop = run(&["claude-desktop", "--host", "https://keefast.example.net"]);

    assert!(
        no_tool.contains("claude-code, codex, cursor, vscode, gemini-cli"),
        "{no_tool}"
    );
    assert!(unknown.contains("notepad"), "{unknown}");
    assert!(no_host.contains("--host"), "{no_host}");
    assert!(cleartext.contains("HTTPS"), "{cleartext}");
    assert!(desktop.contains("can't reach a Headless host"), "{desktop}");
    assert!(desktop.contains("Nothing was asked"), "{desktop}");
}

/// A Headless host on loopback that only plays its part in one request: it takes the request,
/// has it approved at once with the token `kfa_the-new-token`, and answers the confirmations
/// with `confirms` in turn, the last again after that. It keeps each request's path and body.
struct ScriptedHost {
    url: String,
    seen: Arc<std::sync::Mutex<Vec<(String, String)>>>,
}

const NEW_TOKEN: &str = "kfa_the-new-token";
/// The token of another host's pairing, which the tool's config held before.
const OTHER_HOSTS_TOKEN: &str = "kfa_LIVE-token-of-ANOTHER-host";

impl ScriptedHost {
    fn start(confirms: &[(u16, &str, &str)]) -> Self {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.server_addr().to_ip().unwrap());
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let confirms: Vec<(u16, String, String)> = confirms
            .iter()
            .map(|(status, kind, body)| (*status, (*kind).to_owned(), (*body).to_owned()))
            .collect();
        std::thread::spawn(move || {
            let mut confirmed = 0;
            for mut request in server.incoming_requests() {
                let mut body = String::new();
                let _ = request.as_reader().read_to_string(&mut body);
                let path = request.url().to_owned();
                log.lock().unwrap().push((path.clone(), body));
                let (status, kind, answer) = match path.as_str() {
                    "/connect/requests" => (
                        201,
                        "application/json".to_owned(),
                        r#"{"id":"r1","code":"ABCD-EFGH","seconds_left":60}"#.to_owned(),
                    ),
                    "/connect/requests/r1/wait" => (
                        200,
                        "application/json".to_owned(),
                        format!(
                            r#"{{"state":"approved","token":"{NEW_TOKEN}","pairing":"Cursor"}}"#
                        ),
                    ),
                    "/connect/requests/r1/confirm" => {
                        let answer = confirms[confirmed.min(confirms.len() - 1)].clone();
                        confirmed += 1;
                        answer
                    }
                    _ => (404, "text/plain".to_owned(), String::new()),
                };
                let header =
                    tiny_http::Header::from_bytes(&b"Content-Type"[..], kind.as_bytes()).unwrap();
                let _ = request.respond(
                    tiny_http::Response::from_string(answer)
                        .with_status_code(status)
                        .with_header(header),
                );
            }
        });
        Self { url, seen }
    }

    fn confirmations(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(path, _)| path.ends_with("/confirm"))
            .map(|(_, body)| body.clone())
            .collect()
    }

    fn bodies(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(_, body)| body.clone())
            .collect()
    }
}

const CONFIRMED: (u16, &str, &str) = (200, "application/json", r#"{"pairing":"Cursor"}"#);
const PROXY_ERROR: (u16, &str, &str) = (502, "text/html", "<html>502 Bad Gateway</html>");

/// A temporary home whose Cursor config reaches another Headless host with that host's token.
fn connected_elsewhere() -> (tempfile::TempDir, Home, String) {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path());
    let config = Tool::Cursor.config_path(&home);
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let held = format!(
        r#"{{
  "mcpServers": {{
    "keefast": {{
      "url": "https://another-host.example.net/mcp",
      "headers": {{ "Authorization": "Bearer {OTHER_HOSTS_TOKEN}" }}
    }}
  }}
}}
"#
    );
    std::fs::write(&config, &held).unwrap();
    (dir, home, held)
}

fn connect_scripted(
    host: &ScriptedHost,
    home: &Home,
) -> Result<RemoteConnected, RemoteConnectError> {
    connect_tool(
        home,
        Tool::Cursor,
        &RemoteHost::at(&host.url).unwrap(),
        None,
        "",
        &mut |_| {},
    )
}

#[test]
fn the_confirmation_names_the_token_the_config_held_only_by_its_hash() {
    let host = ScriptedHost::start(&[CONFIRMED]);
    let (_dir, home, _) = connected_elsewhere();

    connect_scripted(&host, &home).unwrap();

    for body in host.bodies() {
        assert!(
            !body.contains(OTHER_HOSTS_TOKEN),
            "another host's live token left this machine: {body}"
        );
    }
    let confirmation: Value = serde_json::from_str(&host.confirmations()[0]).unwrap();
    assert_eq!(
        confirmation["replaced_hash"],
        json!(keefast_agent::token_hash(OTHER_HOSTS_TOKEN))
    );
}

#[test]
fn a_confirmation_keefast_refuses_puts_back_the_server_the_config_held() {
    let host = ScriptedHost::start(&[(
        503,
        "application/json",
        r#"{"error":"locked","message":"the Vault on this keefast host is locked"}"#,
    )]);
    let (_dir, home, held) = connected_elsewhere();

    let error = connect_scripted(&host, &home).unwrap_err();

    assert!(
        matches!(&error, RemoteConnectError::Unconfirmed { .. }),
        "{error:?}"
    );
    let said = error.to_string();
    assert!(
        said.contains("made no pairing") && said.contains("locked"),
        "{said}"
    );
    assert!(said.contains("put back"), "{said}");
    // As the tool reads it: the server it held, whole.
    let read = |text: &str| -> Value { serde_json::from_str(text).unwrap() };
    assert_eq!(
        read(&std::fs::read_to_string(Tool::Cursor.config_path(&home)).unwrap()),
        read(&held)
    );
    assert_eq!(host.confirmations().len(), 1, "a refusal is final");
}

#[test]
fn a_proxy_error_on_confirming_is_asked_again() {
    let host = ScriptedHost::start(&[PROXY_ERROR, CONFIRMED]);
    let (_dir, home, _) = connected_elsewhere();

    let connected = connect_scripted(&host, &home).unwrap();

    assert_eq!(connected.pairing, "Cursor");
    assert_eq!(host.confirmations().len(), 2);
    let found = keefast_agent::connect::found(&home, Tool::Cursor)
        .unwrap()
        .unwrap();
    assert_eq!(found.token.as_deref().map(String::as_str), Some(NEW_TOKEN));
}

#[test]
fn a_confirmation_never_answered_leaves_the_config_written_and_says_the_pairing_may_exist() {
    let host = ScriptedHost::start(&[PROXY_ERROR]);
    let (_dir, home, _) = connected_elsewhere();

    let error = connect_scripted(&host, &home).unwrap_err();

    assert!(
        matches!(&error, RemoteConnectError::Unknown { .. }),
        "{error:?}"
    );
    let said = error.to_string();
    assert!(said.contains("may or may not"), "{said}");
    assert!(said.contains("keefast-agent pairing list"), "{said}");
    assert!(
        said.contains("keefast-agent pairing revoke \"Cursor\""),
        "{said}"
    );
    assert!(!said.contains("made no pairing"), "{said}");
    assert!(host.confirmations().len() > 1, "asked again");
    let found = keefast_agent::connect::found(&home, Tool::Cursor)
        .unwrap()
        .unwrap();
    assert_eq!(found.token.as_deref().map(String::as_str), Some(NEW_TOKEN));
}

/// How many pairing requests the audit log's summary records count, all told.
fn counted_unanswered(served: &Served) -> u64 {
    served
        .records(AuditAction::PairingRequest)
        .iter()
        .filter_map(|record| {
            let reason = record.reason.as_deref()?;
            let (count, rest) = reason.split_once(' ')?;
            rest.contains("refused or left unanswered")
                .then(|| count.parse::<u64>().unwrap())
        })
        .sum()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_request_refused_or_unanswered_is_counted_in_the_records_written() {
    let clock = FakeClock::at_unix_seconds(1_900_000_000);
    let served = Served::start_clocked(TIMEOUT, true, Some(&clock)).await;
    let refuse = |times: usize| {
        let url = served.url("/connect/requests");
        async move {
            for _ in 0..times {
                let status = reqwest::Client::new()
                    .post(&url)
                    .header("content-type", "application/json")
                    .body(json!({ "tool": "cursor", "challenge": challenge_of("v") }).to_string())
                    .send()
                    .await
                    .unwrap()
                    .status();
                // No Approver is online.
                assert_eq!(status, 503);
            }
        }
    };

    refuse(200).await;
    // The first is written at once; the rest wait for the hour.
    assert_eq!(counted_unanswered(&served), 1);
    clock.advance(keefast_agent::host::UNANSWERED_SUMMARY_EVERY);
    // What `serve` does every minute, with nothing else happening on the host.
    served.host.write_due_counts();
    assert_eq!(counted_unanswered(&served), 200);

    refuse(5).await;
    assert_eq!(counted_unanswered(&served), 200, "not an hour yet");
    let locking = Arc::clone(&served.host);
    tokio::task::spawn_blocking(move || locking.lock().unwrap())
        .await
        .unwrap();

    assert_eq!(
        counted_unanswered(&served),
        205,
        "locking writes what is counted"
    );
    assert_eq!(served.records(AuditAction::PairingRequest).len(), 3);
}

/// Asks for a pairing as the holder of `verifier`, has `laptop` approve it with `answer`, and
/// takes the token: the request's id and the token.
async fn approved_and_taken(served: &Served, verifier: &str, answer: Value) -> (String, String) {
    let mut approver = served.approver_stream().await;
    let id = served.ask("raw", verifier).await;
    approver.next().await;
    let (status, reply) = served.answer(&id, answer).await;
    assert_eq!(status, 204, "{reply}");
    let (status, taken) = served.wait(&id, verifier).await;
    assert_eq!(status, 200, "{taken}");
    (id, taken["token"].as_str().unwrap().to_owned())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_gone_before_the_confirmation_makes_no_pairing() {
    let served = Served::start(TIMEOUT).await;
    let (id, token) = approved_and_taken(
        &served,
        "verifier-of-a-gone-group",
        json!({ "approve": true, "scope": [served.dev.to_hex()] }),
    )
    .await;
    let dev = served.dev;
    let deleting = Arc::clone(&served.host);
    tokio::task::spawn_blocking(move || {
        deleting
            .edit(|workspace, vault| workspace.delete_group(vault, dev))
            .unwrap()
            .0
            .unwrap();
    })
    .await
    .unwrap();

    let (status, reply) = served
        .confirm(&id, "verifier-of-a-gone-group", &token)
        .await;

    assert_eq!(status, 422, "{reply}");
    assert!(served.pairing("raw").is_none());
    assert!(served.records(AuditAction::Pair).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_confirmation_refused_while_locked_is_taken_once_unlocked() {
    let served = Served::start(TIMEOUT).await;
    let verifier = "verifier-confirming-while-locked";
    let (id, token) = approved_and_taken(&served, verifier, json!({ "approve": true })).await;
    let locking = Arc::clone(&served.host);
    tokio::task::spawn_blocking(move || locking.lock().unwrap())
        .await
        .unwrap();

    let (locked, _) = served.confirm(&id, verifier, &token).await;
    let unlocking = Arc::clone(&served.host);
    tokio::task::spawn_blocking(move || {
        unlocking.unlock(UnlockSecrets::password(PASSWORD)).unwrap()
    })
    .await
    .unwrap();
    let (unlocked, reply) = served.confirm(&id, verifier, &token).await;

    assert_eq!(locked, 503);
    assert_eq!(unlocked, 200, "{reply}");
    assert!(served.pairing("raw").is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_that_could_never_be_taken_is_refused_alike_whatever_the_hosts_state() {
    let served = Served::start(TIMEOUT).await;
    let bad = [
        json!({ "tool": "claude-desktop", "challenge": challenge_of("v") }),
        json!({ "tool": "cursor", "challenge": "not-a-challenge" }),
    ];
    let statuses = |served: &Served| {
        let bad = bad.clone();
        let url = served.url("/connect/requests");
        async move {
            let mut statuses = Vec::new();
            for body in bad {
                let status = reqwest::Client::new()
                    .post(&url)
                    .header("content-type", "application/json")
                    .body(body.to_string())
                    .send()
                    .await
                    .unwrap()
                    .status()
                    .as_u16();
                statuses.push(status);
            }
            statuses
        }
    };

    // No Approver online, then the Vault locked: neither shows through.
    let without_approver = statuses(&served).await;
    let locking = Arc::clone(&served.host);
    tokio::task::spawn_blocking(move || locking.lock().unwrap())
        .await
        .unwrap();
    let locked = statuses(&served).await;

    assert_eq!(without_approver, [400, 400]);
    assert_eq!(locked, [400, 400]);
    assert!(served.records(AuditAction::PairingRequest).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_web_page_cant_ask_wait_or_confirm() {
    let served = Served::start(TIMEOUT).await;
    let _approver = served.approver_stream().await;
    let id = served
        .ask("from the command", "verifier-of-the-command")
        .await;
    let from_a_page = |path: String, body: Value| {
        let url = served.url(&path);
        async move {
            let response = reqwest::Client::new()
                .post(url)
                .header("content-type", "application/json")
                // What a browser sends with a page's POST, a page served under a name that
                // resolves to the host (DNS rebinding) included.
                .header("origin", "http://rebound.example.net")
                .header("x-forwarded-for", "192.0.2.99")
                .body(body.to_string())
                .send()
                .await
                .unwrap();
            (
                response.status().as_u16(),
                response.text().await.unwrap_or_default(),
            )
        }
    };

    let asked = from_a_page(
        "/connect/requests".to_owned(),
        json!({ "tool": "cursor", "name": "a page", "challenge": challenge_of("page") }),
    )
    .await;
    let waited = from_a_page(
        format!("/connect/requests/{id}/wait"),
        json!({ "verifier": "verifier-of-the-command" }),
    )
    .await;
    let confirmed = from_a_page(
        format!("/connect/requests/{id}/confirm"),
        json!({ "verifier": "verifier-of-the-command", "token": "kfa_x" }),
    )
    .await;

    for (status, reply) in [&asked, &waited, &confirmed] {
        assert_eq!(*status, 403, "{reply}");
        assert!(!reply.contains("rebound"), "{reply}");
    }
    assert!(served.pairing("a page").is_none());
}
