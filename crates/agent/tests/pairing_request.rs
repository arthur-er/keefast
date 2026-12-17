//! Connecting an AI tool on another machine (spec #213 seam 3, ADR 0016 "Narrow by default"):
//! `keefast-agent serve` in-process on loopback, `keefast-agent connect`'s requester side
//! (`pairing_request_client::connect_tool`) writing a tool's config in a temporary home
//! directory, and a paired Approver reading its event stream and answering over HTTP, as the
//! desktop does. What is asserted is what the user, the Approver, the tool's config and the audit
//! log see.

mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use keefast_agent::admin::{self, AdminReply, AdminRequest, PairingCreate};
use keefast_agent::connect::{ConnectError, Home, Tool};
use keefast_agent::host::HeadlessHost;
use keefast_agent::listen::Listen;
use keefast_agent::oauth::OAuthServer;
use keefast_agent::pairing_request::challenge_of;
use keefast_agent::pairing_request_client::{
    Refusal, RemoteConnectError, RemoteConnected, RemoteHost, RequestError, connect_tool,
};
use keefast_agent::serve::McpEndpoint;
use keefast_agent::{
    AgentPairing, AgentSettingsExt, ApproverCredentials, ApproverHub, AuditAction, AuditOutcome,
    StandingApproval, StandingApprovalItem,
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
    _file: VaultFile,
}

impl Served {
    /// With Approvers given `timeout` to answer.
    async fn start(timeout: Duration) -> Self {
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
        let (host, _) = HeadlessHost::start(
            Workspace::new(Arc::new(LocalStorage)),
            keefast_agent::host::HostConfig {
                location: file.location(),
                unattended: None,
                secret_store: Arc::new(FakeSecretStore::default()),
                audit_log: file.audit_log(),
                approvers: ApproverHub::with_timeout(timeout),
                approver_credentials: ApproverCredentials::in_memory(),
                oauth: OAuthServer::in_memory(),
            },
        );
        let listen = Listen::new("127.0.0.1:0", None, None).unwrap();
        let endpoint = McpEndpoint::start(Arc::clone(&host), &listen)
            .await
            .unwrap();
        let (_, laptop) = host.approver_credentials().pair("laptop", 0).unwrap();
        let unlocking = Arc::clone(&host);
        tokio::task::spawn_blocking(move || {
            unlocking.unlock(UnlockSecrets::password(PASSWORD)).unwrap()
        })
        .await
        .unwrap();
        Self {
            host,
            endpoint,
            laptop: laptop.to_string(),
            dev,
            root,
            home: tempfile::tempdir().unwrap(),
            _file: file,
        }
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
        }
    }

    /// Answers the pairing request `id` as the `laptop` Approver: the status and the reply.
    async fn answer(&self, id: &str, answer: Value) -> (u16, String) {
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
        self.connect_then(tool, name, |_| {})
    }

    /// As [`Self::connect`], running `meanwhile` with the home directory once the code shows.
    fn connect_then(
        &self,
        tool: Tool,
        name: &str,
        meanwhile: impl FnOnce(&Path) + Send + 'static,
    ) -> (
        mpsc::Receiver<String>,
        tokio::task::JoinHandle<Result<RemoteConnected, RemoteConnectError>>,
    ) {
        let (shown, codes) = mpsc::channel();
        let home = self.home();
        let dir = self.home.path().to_owned();
        let remote = self.remote();
        let name = name.to_owned();
        let running = tokio::task::spawn_blocking(move || {
            let mut meanwhile = Some(meanwhile);
            connect_tool(&home, tool, &remote, None, &name, &mut |request| {
                if let Some(meanwhile) = meanwhile.take() {
                    meanwhile(&dir);
                }
                shown.send(request.code.clone()).unwrap();
            })
        });
        (codes, running)
    }

    fn pairing(&self, name: &str) -> Option<AgentPairing> {
        self.host
            .agent_settings()
            .unwrap()
            .pairings()
            .iter()
            .find(|pairing| pairing.name() == name)
            .cloned()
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
        std::fs::read_to_string(self._file.path.with_file_name("audit.log")).unwrap_or_default()
    }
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

const TIMEOUT: Duration = Duration::from_secs(20);

#[tokio::test(flavor = "multi_thread")]
async fn connect_shows_a_code_and_the_approver_shows_the_same_code_with_the_request() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;

    let (codes, running) = served.connect(Tool::Cursor, "build box");
    let code = shown_code(codes).await;
    let (event, offered) = approver.next().await;
    let id = offered["id"].as_str().unwrap().to_owned();
    served.answer(&id, json!({ "approve": false })).await;
    let _ = running.await.unwrap();

    assert_eq!(event, "pairing_request");
    let request = &offered["request"];
    assert_eq!(request["code"], code.as_str());
    assert_eq!(code.len(), 9, "{code}");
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
    let pairing = served.pairing("build box").expect("the pairing is made");
    assert_eq!(pairing.scope(), &[served.dev]);
    assert!(
        !pairing.can_create(),
        "Connect never lets a pairing create Entries"
    );
    assert_eq!(
        standing(&served, &pairing),
        vec![StandingApproval {
            group: served.dev,
            ends_at: None,
            shells: true,
        }]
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
async fn the_token_is_handed_over_once_and_only_to_the_requester_and_a_request_cant_widen_its_scope()
 {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let http = reqwest::Client::new();
    let verifier = "the-requesters-own-verifier-never-shown-0123456789";

    let asked = http
        .post(served.url("/connect/requests"))
        .body(
            json!({
                "tool": "codex",
                "name": "laptop shell",
                "challenge": challenge_of(verifier),
                // What a requester might add to widen what it gets: never read.
                "scope": [served.root.to_hex()],
                "unattended": true,
                "shells": true,
                "can_create": true,
            })
            .to_string(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(asked.status(), 201);
    let begun: Value = asked.json().await.unwrap();
    let id = begun["id"].as_str().unwrap().to_owned();
    let wait = |verifier: &'static str| {
        let http = http.clone();
        let url = served.url(&format!("/connect/requests/{id}/wait"));
        async move {
            let response = http
                .post(url)
                .body(json!({ "verifier": verifier }).to_string())
                .send()
                .await
                .unwrap();
            (
                response.status().as_u16(),
                response.json::<Value>().await.unwrap(),
            )
        }
    };
    let (_, offered) = approver.next().await;
    served.answer(&id, json!({ "approve": true })).await;
    let stranger = wait("somebody-elses-guess").await;
    let first = wait(verifier).await;
    let second = wait(verifier).await;

    assert_eq!(offered["request"]["code"], begun["code"]);
    assert_eq!(stranger.0, 404, "{}", stranger.1);
    assert!(stranger.1.get("token").is_none());
    assert_eq!(first.0, 200, "{}", first.1);
    assert_eq!(first.1["state"], "approved");
    assert_eq!(first.1["pairing"], "laptop shell");
    let token = first.1["token"].as_str().unwrap();
    assert!(token.starts_with("kfa_"));
    assert_eq!(second.0, 404, "{}", second.1);
    assert_eq!(second.1, json!({ "state": "gone" }));
    let pairing = served.pairing("laptop shell").unwrap();
    assert!(pairing.scope().is_empty());
    assert!(!pairing.can_create());
    assert!(standing(&served, &pairing).is_empty());
    assert!(
        !served.log_text().contains(token),
        "the audit log never holds the token"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_denied_request_fails_clearly_and_writes_nothing() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let before = served.host.agent_settings().unwrap().pairings().len();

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
    assert_eq!(
        served.host.agent_settings().unwrap().pairings().len(),
        before
    );
    let answered = served.records(AuditAction::Pair);
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0].outcome, AuditOutcome::Denied);
    assert_eq!(answered[0].approver.as_deref(), Some("laptop"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_nobody_answers_expires_at_the_approver_timeout_and_writes_nothing() {
    let served = Served::start(Duration::from_secs(3)).await;
    let mut approver = served.approver_stream().await;
    let before = served.host.agent_settings().unwrap().pairings().len();

    let started = Instant::now();
    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    let outcome = running.await.unwrap();
    let dismissed = approver.next().await;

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
    assert_eq!(
        served.host.agent_settings().unwrap().pairings().len(),
        before
    );
    assert_eq!(dismissed.0, "dismissed");
    assert_eq!(dismissed.1["id"], offered["id"]);
    let answered = served.records(AuditAction::Pair);
    assert_eq!(answered.len(), 1);
    assert_eq!(answered[0].outcome, AuditOutcome::Denied);
    // Answering it now is too late.
    let late = served
        .answer(offered["id"].as_str().unwrap(), json!({ "approve": true }))
        .await;
    assert_eq!(late.0, 409, "{}", late.1);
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
    let asked = served.records(AuditAction::PairingRequest);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].outcome, AuditOutcome::Denied);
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
    let http = reqwest::Client::new();
    let ask = |from: &str| {
        let http = http.clone();
        let url = served.url("/connect/requests");
        let from = from.to_owned();
        async move {
            http.post(url)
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
async fn each_request_and_its_approval_are_in_the_audit_log_without_the_token() {
    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;

    let (codes, running) = served.connect(Tool::Cursor, "build box");
    shown_code(codes).await;
    let (_, offered) = approver.next().await;
    served
        .answer(offered["id"].as_str().unwrap(), json!({ "approve": true }))
        .await;
    running.await.unwrap().unwrap();

    let asked = served.records(AuditAction::PairingRequest);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].outcome, AuditOutcome::Allowed);
    assert_eq!(asked[0].pairing, "build box");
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

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_config_that_cant_be_written_once_approved_has_its_pairing_revoked_on_the_host() {
    use std::os::unix::fs::PermissionsExt;

    let served = Served::start(TIMEOUT).await;
    let mut approver = served.approver_stream().await;
    let cursor_dir: PathBuf = served.home.path().join(".cursor");
    std::fs::create_dir_all(&cursor_dir).unwrap();
    let locked_dir = cursor_dir.clone();

    // Once it asked, the tool's directory stops taking new files.
    let (codes, running) = served.connect_then(Tool::Cursor, "build box", move |_| {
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
    let RemoteConnectError::Write {
        pairing, revoked, ..
    } = &error
    else {
        panic!("expected the write to fail, got {error:?}");
    };
    assert_eq!(pairing, "build box");
    assert_eq!(revoked, &Ok(()));
    assert!(
        served.pairing("build box").is_none(),
        "the pairing is revoked"
    );
    let revocations = served.records(AuditAction::Revoke);
    assert_eq!(revocations.len(), 1);
    assert_eq!(revocations[0].outcome, AuditOutcome::Allowed);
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

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_connect_command_shows_the_code_and_says_what_it_wrote_once_approved() {
    use std::io::BufRead;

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
    let (lines, printed) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines() {
            let _ = lines.send(line.unwrap());
        }
    });

    let (_, offered) = approver.next().await;
    let code_line = tokio::task::spawn_blocking(move || {
        let line = printed.recv_timeout(Duration::from_secs(10)).unwrap();
        (line, printed)
    })
    .await
    .unwrap();
    served
        .answer(offered["id"].as_str().unwrap(), json!({ "approve": true }))
        .await;
    let output = tokio::task::spawn_blocking(move || child.wait_with_output().unwrap())
        .await
        .unwrap();
    let rest: Vec<String> = code_line.1.try_iter().collect();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        code_line.0,
        format!("Code: {}", offered["request"]["code"].as_str().unwrap())
    );
    let said = rest.join("\n");
    assert!(said.contains("Connected Codex"), "{said}");
    assert!(said.contains("“ci runner”"), "{said}");
    assert!(!said.contains("kfa_"), "the token is never printed: {said}");
    let config = std::fs::read_to_string(served.home.path().join(".codex/config.toml")).unwrap();
    assert!(config.contains(&served.url("/mcp")), "{config}");
    assert!(served.pairing("ci runner").is_some());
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
