//! `keefast-agent serve`, `unlock`, `lock` and `status` as an operator runs them, as processes:
//! serve starts locked, unlock reads the Master key from its input and opens the Vault, a wrong
//! Master key says so, and lock locks it again; `pairing` pairs an Agent and prints its token
//! once, lists the pairings and revokes one; and `run` uses a secret once the desktop app
//! allows it, is denied before, and `log` shows both (#156's "Done when", on one machine), or
//! gets it unattended under a Standing approval, which `log` names; and
//! `pairing approve` lets an MCP client in by the code its OAuth consent page shows (#158);
//! and `store` saves a piped value no tool call returned, only in the pairing's own subgroup
//! (#160's "Done when").

#![cfg(unix)]

mod support;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use keefast_agent::approver::ApproverAnswer;
use keefast_agent::approver_client::{
    AgentHost, ApproverClient, ApproverClientEvent, answer_prompt,
};
use keefast_agent::{
    AgentDecision, AgentPrompt, AgentSettingsExt, AgentUse, StandingApproval, StandingApprovalsExt,
};
use keefast_core::EntryFields;
use secrecy::SecretString;
use support::{FakeClock, KEEPASSXC_KDBX4, PASSWORD, VaultFile};
use tempfile::TempDir;

const AGENT: &str = env!("CARGO_BIN_EXE_keefast-agent");

/// `keefast-agent serve`, stopped when dropped.
struct Serve {
    child: Child,
    socket: PathBuf,
    /// Where Agents reach it, from the line it prints when it starts.
    url: std::sync::mpsc::Receiver<String>,
    /// Every line it has printed, on its output and error streams.
    printed: Arc<Mutex<Vec<String>>>,
    _dir: TempDir,
}

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serve(file: &VaultFile) -> Serve {
    serve_with_flags(file, &[])
}

/// `keefast-agent serve` with `flags` besides those every test gives it.
fn serve_with_flags(file: &VaultFile, flags: &[&str]) -> Serve {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("admin.sock");
    let child = Command::new(AGENT)
        // Port 0, as tests run side by side: the default port would be taken.
        .args(["serve", "--listen", "127.0.0.1:0", "--vault"])
        .arg(&file.path)
        .arg("--admin-socket")
        .arg(&socket)
        .arg("--state-dir")
        .arg(dir.path().join("state"))
        .args(flags)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = child;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let printed = Arc::new(Mutex::new(Vec::new()));
    let (send, url) = std::sync::mpsc::channel();
    let output_printed = Arc::clone(&printed);
    thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            output_printed.lock().unwrap().push(line);
        }
    });
    let error_printed = Arc::clone(&printed);
    thread::spawn(move || {
        use std::io::BufRead;
        for line in std::io::BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if let Some((_, url)) = line.split_once("Agents connect to ") {
                let _ = send.send(url.trim().to_owned());
            }
            error_printed.lock().unwrap().push(line);
        }
    });
    let until = Instant::now() + Duration::from_secs(10);
    while !socket.exists() && Instant::now() < until {
        thread::sleep(Duration::from_millis(20));
    }
    Serve {
        child,
        socket,
        url,
        printed,
        _dir: dir,
    }
}

fn run(socket: &Path, args: &[&str], input: &str) -> Output {
    let mut child = Command::new(AGENT)
        .args(args)
        .arg("--admin-socket")
        .arg(socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned() + &String::from_utf8_lossy(&output.stderr)
}

#[test]
fn serve_starts_locked_and_unlock_opens_it_with_the_master_key() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);

    let before = run(&served.socket, &["status"], "");
    let unlock = run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let after = run(&served.socket, &["status"], "");

    assert!(before.status.success(), "{}", text(&before));
    assert!(text(&before).contains("locked"), "{}", text(&before));
    assert!(unlock.status.success(), "{}", text(&unlock));
    assert!(text(&after).contains("unlocked"), "{}", text(&after));
}

#[test]
fn unlock_with_a_wrong_master_key_says_so_and_fails() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);

    let unlock = run(&served.socket, &["unlock"], "not-the-password\n");

    assert!(!unlock.status.success());
    assert!(
        text(&unlock).contains("Master key is wrong"),
        "{}",
        text(&unlock)
    );
}

#[test]
fn lock_locks_the_vault_again() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));

    let lock = run(&served.socket, &["lock"], "");
    let status = run(&served.socket, &["status"], "");

    assert!(lock.status.success(), "{}", text(&lock));
    assert!(!text(&status).contains("unlocked"), "{}", text(&status));
}

/// `keefast-agent serve` with these arguments, run to see whether it refuses to start.
fn serve_with(file: &VaultFile, args: &[&str]) -> Output {
    let dir = tempfile::tempdir().unwrap();
    Command::new(AGENT)
        .args(["serve", "--vault"])
        .arg(&file.path)
        .arg("--admin-socket")
        .arg(dir.path().join("admin.sock"))
        .arg("--state-dir")
        .arg(dir.path().join("state"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn serve_refuses_a_listen_address_other_machines_reach_without_tls() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);

    for address in ["0.0.0.0:7807", "192.0.2.10:7807", "[::]:7807"] {
        let refused = serve_with(&file, &["--listen", address]);

        assert!(!refused.status.success(), "{address}: {}", text(&refused));
        assert!(
            text(&refused).contains("TLS"),
            "{address}: {}",
            text(&refused)
        );
    }
}

#[test]
fn serve_refuses_half_of_a_tls_setup() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);

    let refused = serve_with(
        &file,
        &[
            "--listen",
            "0.0.0.0:7807",
            "--tls-cert",
            "/etc/ssl/agents.pem",
        ],
    );

    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(text(&refused).contains("--tls-key"), "{}", text(&refused));
}

#[test]
fn serve_refuses_a_listen_address_it_cannot_read() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);

    let refused = serve_with(&file, &["--listen", "agents.example.com"]);

    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(text(&refused).contains("--listen"), "{}", text(&refused));
}

#[test]
fn serve_refuses_an_audit_log_retention_it_cannot_read() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);

    for (flag, value) in [
        ("--log-max-size", "lots"),
        ("--log-max-size", "1K"),
        ("--log-keep", "-1"),
    ] {
        let refused = serve_with(&file, &["--listen", "127.0.0.1:0", flag, value]);

        assert!(
            !refused.status.success(),
            "{flag} {value}: {}",
            text(&refused)
        );
        assert!(text(&refused).contains(flag), "{}", text(&refused));
    }
}

#[test]
fn serve_listens_on_loopback_without_tls() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("admin.sock");
    let mut child = Command::new(AGENT)
        .args(["serve", "--listen", "[::1]:0", "--vault"])
        .arg(&file.path)
        .arg("--admin-socket")
        .arg(&socket)
        .arg("--state-dir")
        .arg(dir.path().join("state"))
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while !socket.exists() && Instant::now() < until {
        thread::sleep(Duration::from_millis(20));
    }

    let status = run(&socket, &["status"], "");
    let _ = child.kill();
    let _ = child.wait();

    assert!(status.status.success(), "{}", text(&status));
}

#[test]
fn pairing_create_prints_the_token_once_and_list_shows_the_pairing() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));

    let created = run(
        &served.socket,
        &["pairing", "create", "claude", "--agent-group", "Agents"],
        "",
    );
    let listed = run(&served.socket, &["pairing", "list"], "");

    assert!(created.status.success(), "{}", text(&created));
    let token = String::from_utf8_lossy(&created.stdout).trim().to_owned();
    assert!(token.starts_with("kfa_"), "{}", text(&created));
    assert!(listed.status.success(), "{}", text(&listed));
    assert!(
        text(&listed).contains("Agent group: Agents"),
        "{}",
        text(&listed)
    );
    assert!(text(&listed).contains("claude"), "{}", text(&listed));
    assert!(!text(&listed).contains(&token), "{}", text(&listed));
}

#[test]
fn pairing_create_without_an_agent_group_says_how_to_choose_one() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));

    let refused = run(&served.socket, &["pairing", "create", "claude"], "");

    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(
        text(&refused).contains("--agent-group"),
        "{}",
        text(&refused)
    );
}

#[test]
fn pairing_needs_the_vault_unlocked() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);

    let refused = run(&served.socket, &["pairing", "list"], "");

    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(text(&refused).contains("locked"), "{}", text(&refused));
}

#[test]
fn pairing_revoke_removes_the_pairing_and_keeps_it_removed_after_a_restart() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    run(
        &served.socket,
        &["pairing", "create", "claude", "--agent-group", "Agents"],
        "",
    );
    run(
        &served.socket,
        &["pairing", "create", "codex", "--reads", "Agents/claude"],
        "",
    );

    let revoked = run(&served.socket, &["pairing", "revoke", "claude"], "");
    drop(served);
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let listed = run(&served.socket, &["pairing", "list"], "");

    assert!(revoked.status.success(), "{}", text(&revoked));
    assert!(
        text(&listed).contains("codex, an Agent pairing, which also reads Agents/claude"),
        "{}",
        text(&listed)
    );
    assert!(!text(&listed).contains("\nclaude"), "{}", text(&listed));
}

/// The status and body of `GET <route>` at the host `url` with `token`.
fn get(url: &str, route: &str, token: &str) -> (u16, String) {
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut response = agent
        .get(&url.replace("/mcp", route))
        .header("authorization", &format!("Bearer {token}"))
        .call()
        .unwrap();
    let status = response.status().as_u16();
    (status, response.body_mut().read_to_string().unwrap())
}

#[test]
fn pairing_add_gateway_prints_its_token_once_list_shows_its_kind_and_it_reaches_only_the_gateway_api()
 {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let claude = run(
        &served.socket,
        &["pairing", "add", "claude", "--agent-group", "Agents"],
        "",
    );
    let claude = String::from_utf8_lossy(&claude.stdout).trim().to_owned();

    let added = run(
        &served.socket,
        &[
            "pairing",
            "add",
            "--gateway",
            "agentes",
            "--read",
            "Agents/claude",
            "--write",
        ],
        "",
    );
    let listed = run(&served.socket, &["pairing", "list"], "");

    assert!(added.status.success(), "{}", text(&added));
    let token = String::from_utf8_lossy(&added.stdout).trim().to_owned();
    assert!(token.starts_with("kfa_"), "{}", text(&added));
    assert!(
        text(&listed).contains("agentes, a Gateway pairing, which also reads Agents/claude"),
        "{}",
        text(&listed)
    );
    assert!(
        text(&listed).contains("claude, an Agent pairing"),
        "{}",
        text(&listed)
    );
    assert!(!text(&listed).contains(&token), "{}", text(&listed));
    let (status, whoami) = get(&url, "/gateway/v1/whoami", &token);
    assert_eq!(status, 200, "{whoami}");
    let whoami: serde_json::Value = serde_json::from_str(&whoami).unwrap();
    assert_eq!(whoami["pairing"], "agentes");
    assert_eq!(
        whoami["subgroups"],
        serde_json::json!(["Agents/agentes", "Agents/claude"])
    );
    assert_eq!(whoami["canWrite"], true);
    assert_eq!(get(&url, "/gateway/v1/items", &claude).0, 401);
}

#[test]
fn pairing_add_takes_group_paths_from_the_root_or_the_whole_vault_and_refuses_one_that_isnt_there()
{
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let dev = workspace.create_group(vault, root, "Dev").unwrap();
    let github = workspace.create_group(vault, dev, "GitHub").unwrap();
    for (group, title) in [(github, "deploy key"), (root, "bank login")] {
        let fields = EntryFields {
            title: title.to_owned(),
            username: "someone".to_owned(),
            url: "https://example.com".to_owned(),
            password: SecretString::from(format!("{title} value")),
            ..EntryFields::default()
        };
        workspace.create_entry(vault, group, &fields).unwrap();
    }
    // A pairing whose scope holds a Group since moved to the Recycle Bin.
    let agents = workspace.create_group(vault, root, "Agents").unwrap();
    workspace.set_agent_group(vault, agents).unwrap();
    let old = workspace.create_group(vault, root, "Old").unwrap();
    workspace
        .create_gateway_pairing(vault, "archived", vec![dev, old], false)
        .unwrap();
    workspace.delete_group(vault, old).unwrap();
    workspace.save_vault(vault).unwrap();
    drop(workspace);
    let served = serve(&file);
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));

    let blank = run(
        &served.socket,
        &["pairing", "add", "--gateway", "ci", "--read", " "],
        "",
    );
    let dev_only = run(
        &served.socket,
        &["pairing", "add", "--gateway", "dev", "--read", "Dev/GitHub"],
        "",
    );
    let whole = run(
        &served.socket,
        &["pairing", "add", "--gateway", "everything", "--whole-vault"],
        "",
    );
    let missing = run(
        &served.socket,
        &["pairing", "add", "codex", "--read", "Dev/GitLab"],
        "",
    );
    let listed = run(&served.socket, &["pairing", "list"], "");

    let token = |added: &std::process::Output| {
        assert!(added.status.success(), "{}", text(added));
        String::from_utf8_lossy(&added.stdout).trim().to_owned()
    };
    let titles = |token: &str| -> Vec<String> {
        let (status, body) = get(&url, "/gateway/v1/items", token);
        assert_eq!(status, 200, "{body}");
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        let items = body
            .as_array()
            .or(body["items"].as_array())
            .unwrap()
            .clone();
        let mut titles: Vec<String> = items
            .iter()
            .map(|item| item["title"].as_str().unwrap_or_default().to_owned())
            .collect();
        titles.sort();
        titles
    };
    let dev_titles = titles(&token(&dev_only));
    let whole_titles = titles(&token(&whole));
    assert_eq!(dev_titles, ["deploy key"]);
    assert!(
        whole_titles.contains(&"deploy key".to_owned()),
        "{whole_titles:?}"
    );
    assert!(
        whole_titles.contains(&"bank login".to_owned()),
        "{whole_titles:?}"
    );
    assert!(!missing.status.success(), "{}", text(&missing));
    assert!(
        text(&missing).contains("no Group at Dev/GitLab"),
        "{}",
        text(&missing)
    );
    assert!(
        text(&listed).contains("dev, a Gateway pairing, which also reads Dev/GitHub"),
        "{}",
        text(&listed)
    );
    assert!(
        text(&listed).contains("everything, a Gateway pairing, which also reads the whole Vault"),
        "{}",
        text(&listed)
    );
    assert!(!text(&listed).contains("codex"), "{}", text(&listed));
    assert!(!blank.status.success(), "{}", text(&blank));
    assert!(text(&blank).contains("names no Group"), "{}", text(&blank));
    assert!(!text(&listed).contains("ci,"), "{}", text(&listed));
    assert!(
        text(&listed).contains("archived, a Gateway pairing, which also reads Dev\n"),
        "{}",
        text(&listed)
    );
}

/// The status and body of `POST <route>` at the host `url` with `token` and the JSON `body`.
fn post(url: &str, route: &str, token: &str, body: &str) -> (u16, String) {
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut response = agent
        .post(&url.replace("/mcp", route))
        .header("authorization", &format!("Bearer {token}"))
        .header("content-type", "application/json")
        .send(body)
        .unwrap();
    let status = response.status().as_u16();
    (status, response.body_mut().read_to_string().unwrap())
}

#[test]
fn a_gateways_resolves_are_in_the_log_with_their_unverified_claim_and_no_value_is_printed() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let agents = workspace.create_group(vault, root, "Agents").unwrap();
    workspace.set_agent_group(vault, agents).unwrap();
    let gateway = workspace
        .create_gateway_pairing(vault, "agentes", vec![], false)
        .unwrap();
    let fields = EntryFields {
        title: "OPENAI_API_KEY".to_owned(),
        password: SecretString::from("sk-the-real-key-value"),
        ..EntryFields::default()
    };
    let key = workspace
        .create_entry(vault, gateway.pairing.group(), &fields)
        .unwrap();
    workspace.save_vault(vault).unwrap();
    drop(workspace);
    let token = gateway.token.to_string();
    let served = serve(&file);
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let resolve = format!(
        "/gateway/v1/items/{}/resolve",
        keefast_agent::gateway::reference(key)
    );

    let resolved = post(
        &url,
        &resolve,
        &token,
        r#"{"field":"key","for":{"agent":"deploy-bot","person":"ana","run":"r-42"}}"#,
    );
    let unclaimed = post(&url, &resolve, &token, r#"{"field":"key"}"#);
    let malformed = post(
        &url,
        &resolve,
        &token,
        r#"{"field":"sk-the-real-key-value"}"#,
    );
    let missing = post(
        &url,
        "/gateway/v1/items/00000000-0000-4000-8000-000000000000/resolve",
        &token,
        r#"{"field":"key"}"#,
    );
    let log = text(&run(&served.socket, &["log"], ""));

    assert_eq!(resolved.0, 200, "{}", resolved.1);
    assert!(resolved.1.contains("sk-the-real-key-value"));
    assert_eq!(unclaimed.0, 200, "{}", unclaimed.1);
    assert_eq!(malformed.0, 400, "{}", malformed.1);
    assert!(
        !malformed.1.contains("sk-the-real-key-value"),
        "{}",
        malformed.1
    );
    assert_eq!(missing.0, 404, "{}", missing.1);
    assert!(
        log.contains("agentes (gateway)  resolve OPENAI_API_KEY ("),
        "{log}"
    );
    assert!(
        log.contains("for agent deploy-bot, person ana, run r-42 (claimed, unverified)"),
        "{log}"
    );
    assert!(log.contains("resolve  denied: not found"), "{log}");
    assert!(!log.contains("sk-the-real-key-value"), "{log}");
    let printed = served.printed.lock().unwrap().join("\n");
    assert!(!printed.contains("sk-the-real-key-value"), "{printed}");
}

/// The status of opening the Approver prompt stream at the host `url` with `token`.
fn approver_stream_status(url: &str, token: &str) -> u16 {
    let events = url.replace("/mcp", "/approver/events");
    let agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_recv_body(Some(Duration::from_millis(100)))
        .build()
        .new_agent();
    agent
        .get(&events)
        .header("authorization", &format!("Bearer {token}"))
        .call()
        .unwrap()
        .status()
        .as_u16()
}

#[test]
fn pairing_approver_prints_an_approvers_token_once_even_while_locked_and_revoking_it_shuts_it_out()
{
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let served = serve(&file);
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();

    let paired = run(&served.socket, &["pairing", "approver", "laptop"], "");
    let token = String::from_utf8_lossy(&paired.stdout).trim().to_owned();
    let listed = run(&served.socket, &["pairing", "approvers"], "");
    let opened = approver_stream_status(&url, &token);
    let revoked = run(
        &served.socket,
        &["pairing", "revoke-approver", "laptop"],
        "",
    );
    let shut_out = approver_stream_status(&url, &token);
    let again = run(
        &served.socket,
        &["pairing", "revoke-approver", "laptop"],
        "",
    );

    assert!(paired.status.success(), "{}", text(&paired));
    assert!(token.starts_with("kfapprover_"), "{}", text(&paired));
    assert!(
        text(&paired).contains("Settings → Agent hosts"),
        "{}",
        text(&paired)
    );
    assert!(text(&listed).contains("laptop"), "{}", text(&listed));
    assert!(!text(&listed).contains(&token), "{}", text(&listed));
    assert_eq!(opened, 200);
    assert!(revoked.status.success(), "{}", text(&revoked));
    assert_eq!(shut_out, 401);
    assert!(!again.status.success(), "{}", text(&again));
}

/// A Vault file with an Agent group, `Agents`, holding `GitHub/token`, which the pairing
/// `claude` reads; and claude's token.
fn vault_with_a_github_token() -> (VaultFile, String) {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let agents = workspace.create_group(vault, root, "Agents").unwrap();
    let github = workspace.create_group(vault, agents, "GitHub").unwrap();
    workspace.set_agent_group(vault, agents).unwrap();
    let claude = workspace
        .create_agent_pairing(vault, "claude", vec![github], false)
        .unwrap();
    let fields = EntryFields {
        title: "token".to_owned(),
        password: SecretString::from("ghp_the-real-token-value"),
        ..EntryFields::default()
    };
    workspace.create_entry(vault, github, &fields).unwrap();
    workspace.save_vault(vault).unwrap();
    (file, claude.token.to_string())
}

/// The desktop app allowing claude to use `GitHub/token` with `program`, in the Entry
/// editor: a decision saved into the Vault file, which the Headless host Merges.
fn allow_in_the_desktop_app(file: &VaultFile, program: &str) {
    let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_100));
    let settings = workspace.agent_settings(vault).unwrap();
    let claude = settings.pairings()[0].id().clone();
    let entry = workspace
        .readable_vault(vault)
        .unwrap()
        .vault()
        .root()
        .all_entries()
        .find(|entry| entry.title() == "token")
        .unwrap()
        .id();
    workspace
        .remember_agent_decision(
            vault,
            entry,
            &claude,
            &AgentUse::Program(program.to_owned()),
            AgentDecision::Allow,
        )
        .unwrap();
    workspace.save_vault(vault).unwrap();
}

fn run_with_token(url: &str, token: &str) -> Output {
    Command::new(AGENT)
        .args([
            "run",
            "--env",
            "GH_TOKEN=Agents/GitHub/token#password",
            "--",
        ])
        .args(["printenv", "GH_TOKEN"])
        .env("KEEFAST_AGENT_URL", url)
        .env("KEEFAST_AGENT_TOKEN", token)
        .output()
        .unwrap()
}

#[test]
fn run_under_a_standing_approval_gets_its_value_unattended_and_the_log_says_so() {
    let (file, token) = vault_with_a_github_token();
    let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_100));
    let settings = workspace.agent_settings(vault).unwrap();
    let claude = settings.pairings()[0].clone();
    let github = claude.scope()[0];
    workspace
        .set_standing_approval(
            vault,
            claude.id(),
            StandingApproval {
                group: github,
                ends_at: None,
                shells: false,
            },
        )
        .unwrap();
    workspace.save_vault(vault).unwrap();
    drop(workspace);
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();

    let unattended = run_with_token(&url, &token);

    assert!(unattended.status.success(), "{}", text(&unattended));
    let log = text(&run(&served.socket, &["log"], ""));
    assert!(
        log.contains("with printenv  allowed by Standing approval"),
        "{log}"
    );
}

#[test]
fn run_of_an_entry_marked_always_ask_is_denied_with_no_approver_even_under_a_standing_approval() {
    let (file, token) = vault_with_a_github_token();
    let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_100));
    let settings = workspace.agent_settings(vault).unwrap();
    let claude = settings.pairings()[0].clone();
    let github = claude.scope()[0];
    let entry = workspace
        .readable_vault(vault)
        .unwrap()
        .vault()
        .group(github)
        .unwrap()
        .entries()[0]
        .id();
    workspace
        .set_standing_approval(
            vault,
            claude.id(),
            StandingApproval {
                group: github,
                ends_at: None,
                shells: false,
            },
        )
        .unwrap();
    workspace.set_always_ask(vault, entry, true).unwrap();
    workspace.save_vault(vault).unwrap();
    drop(workspace);
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();

    let refused = run_with_token(&url, &token);

    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(!text(&refused).contains("ghp_the-real-token-value"));
    let log = text(&run(&served.socket, &["log"], ""));
    assert!(
        log.contains("with printenv  denied by Always ask: no Approver to ask"),
        "{log}"
    );
}

#[test]
fn run_is_denied_until_the_desktop_app_allows_it_and_the_log_shows_both() {
    let (file, token) = vault_with_a_github_token();
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();

    let denied = run_with_token(&url, &token);
    allow_in_the_desktop_app(&file, "printenv");
    let until = Instant::now() + Duration::from_secs(15);
    let allowed = loop {
        let ran = run_with_token(&url, &token);
        if ran.status.success() || Instant::now() > until {
            break ran;
        }
        thread::sleep(Duration::from_millis(200));
    };
    let log = run(&served.socket, &["log"], "");

    assert_eq!(denied.status.code(), Some(125), "{}", text(&denied));
    assert!(text(&denied).contains("Entry editor"), "{}", text(&denied));
    assert!(allowed.status.success(), "{}", text(&allowed));
    // printenv printed the value, and run redacted it.
    assert_eq!(
        String::from_utf8_lossy(&allowed.stdout).trim(),
        "[redacted by keefast]"
    );
    let log = text(&log);
    assert!(log.contains("claude  use token"), "{log}");
    assert!(log.contains("with printenv  denied"), "{log}");
    assert!(log.contains("with printenv  allowed"), "{log}");
    assert!(!log.contains("ghp_the-real-token-value"), "{log}");
}

/// A desktop keefast paired with the host as an Approver, connected, answering every prompt it
/// hears with `answer`; and the prompts it heard.
fn approver_answering(
    socket: &Path,
    url: &str,
    answer: ApproverAnswer,
) -> (ApproverClient, std::sync::mpsc::Receiver<AgentPrompt>) {
    let paired = run(socket, &["pairing", "approver", "desktop"], "");
    let token = String::from_utf8_lossy(&paired.stdout).trim().to_owned();
    let host = AgentHost {
        url: url.to_owned(),
        token: zeroize::Zeroizing::new(token),
        certificate: None,
    };
    let (heard, prompts) = std::sync::mpsc::channel();
    let (connected, is_connected) = std::sync::mpsc::channel();
    let answering = host.clone();
    let client = ApproverClient::start(host, move |event| match event {
        ApproverClientEvent::Connected => {
            let _ = connected.send(());
        }
        ApproverClientEvent::Prompt { id, prompt, .. } => {
            let _ = heard.send(prompt);
            // Answered from another thread, as the desktop's user would, while the stream reads on.
            let answering = answering.clone();
            thread::spawn(move || answer_prompt(&answering, &id, answer));
        }
        _ => {}
    });
    is_connected.recv_timeout(Duration::from_secs(10)).unwrap();
    (client, prompts)
}

#[test]
fn run_against_a_remote_host_prompts_the_approver_and_a_remembered_allow_skips_the_prompt() {
    let (file, token) = vault_with_a_github_token();
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();
    let allow = ApproverAnswer {
        allow: true,
        remember: true,
    };
    let (_desktop, prompts) = approver_answering(&served.socket, &url, allow);

    let first = run_with_token(&url, &token);
    let second = run_with_token(&url, &token);

    assert!(first.status.success(), "{}", text(&first));
    assert!(second.status.success(), "{}", text(&second));
    let heard: Vec<AgentPrompt> = prompts.try_iter().collect();
    assert_eq!(heard.len(), 1, "{heard:?}");
    assert_eq!(heard[0].command, ["printenv", "GH_TOKEN"]);
    let log = text(&run(&served.socket, &["log"], ""));
    assert!(
        log.contains("with printenv  allowed: allowed and remembered at a prompt"),
        "{log}"
    );
}

#[test]
fn run_is_denied_when_the_approver_denies() {
    let (file, token) = vault_with_a_github_token();
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();
    let deny = ApproverAnswer {
        allow: false,
        remember: false,
    };
    let (_desktop, prompts) = approver_answering(&served.socket, &url, deny);

    let denied = run_with_token(&url, &token);

    assert_eq!(denied.status.code(), Some(125), "{}", text(&denied));
    assert!(text(&denied).contains("doesn't allow"), "{}", text(&denied));
    assert_eq!(prompts.try_iter().count(), 1);
}

/// A plain HTTP client that doesn't follow redirects and doesn't treat 4xx as errors.
fn browser() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

fn query_param(url: &str, name: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

/// The status of an MCP initialize request with `token`.
fn mcp_status(url: &str, token: &str) -> u16 {
    browser()
        .post(url)
        .header("authorization", &format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .send(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#)
        .unwrap()
        .status()
        .as_u16()
}

#[test]
fn pairing_approve_lets_an_oauth_client_in_by_the_code_its_consent_page_shows() {
    let (file, _) = vault_with_a_github_token();
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let mcp = served.url.recv_timeout(Duration::from_secs(10)).unwrap();
    let base = mcp.trim_end_matches("/mcp").to_owned();
    let redirect = "http://localhost:4444/callback";
    let registered: serde_json::Value = serde_json::from_str(
        &browser()
            .post(&format!("{base}/oauth/register"))
            .header("content-type", "application/json")
            .send(
                serde_json::json!({ "client_name": "Executor", "redirect_uris": [redirect] })
                    .to_string(),
            )
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap(),
    )
    .unwrap();
    let client = registered["client_id"].as_str().unwrap().to_owned();
    let verifier = "v".repeat(64);
    let challenge = {
        use base64::Engine;
        use sha2::Digest;
        base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(sha2::Sha256::digest(verifier.as_bytes()))
    };
    let authorize = browser()
        .get(&format!(
            "{base}/oauth/authorize?{}",
            form(&[
                ("response_type", "code"),
                ("client_id", &client),
                ("redirect_uri", redirect),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("state", "s1"),
                ("resource", &mcp),
            ])
        ))
        .call()
        .unwrap();
    let page_path = authorize.headers()["location"].to_str().unwrap().to_owned();
    let page = browser()
        .get(&format!("{base}{page_path}"))
        .call()
        .unwrap()
        .body_mut()
        .read_to_string()
        .unwrap();
    let code = page
        .split("<b>")
        .nth(1)
        .and_then(|rest| rest.split("</b>").next())
        .unwrap()
        .to_owned();

    let approved = run(
        &served.socket,
        &[
            "pairing", "approve", &code, "--name", "executor", "--read", "GitHub", "--write",
        ],
        "",
    );
    let back = browser()
        .get(&format!("{base}{page_path}"))
        .call()
        .unwrap()
        .headers()["location"]
        .to_str()
        .unwrap()
        .to_owned();
    let tokens: serde_json::Value = serde_json::from_str(
        &browser()
            .post(&format!("{base}/oauth/token"))
            .header("content-type", "application/x-www-form-urlencoded")
            .send(form(&[
                ("grant_type", "authorization_code"),
                ("code", &query_param(&back, "code").unwrap()),
                ("redirect_uri", redirect),
                ("client_id", &client),
                ("code_verifier", &verifier),
            ]))
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap(),
    )
    .unwrap();
    let access = tokens["access_token"].as_str().unwrap().to_owned();
    let listed = run(&served.socket, &["pairing", "list"], "");
    let paired = mcp_status(&mcp, &access);
    let revoked = run(&served.socket, &["pairing", "revoke", "executor"], "");
    let after_revoking = mcp_status(&mcp, &access);
    let revoked_again = run(&served.socket, &["pairing", "revoke", "executor"], "");

    assert!(approved.status.success(), "{}", text(&approved));
    assert!(
        text(&approved).contains("approved Executor as the Agent pairing executor"),
        "{}",
        text(&approved)
    );
    assert!(back.starts_with(redirect), "{back}");
    assert_eq!(query_param(&back, "state").as_deref(), Some("s1"));
    assert!(
        text(&listed).contains(
            "executor, an Agent pairing, which also reads Agents/GitHub, and may create Entries"
        ),
        "{}",
        text(&listed)
    );
    assert_eq!(paired, 200);
    assert!(revoked.status.success(), "{}", text(&revoked));
    assert_eq!(after_revoking, 401);
    assert!(!revoked_again.status.success());
    assert!(
        text(&revoked_again).contains("there is no pairing called executor"),
        "{}",
        text(&revoked_again)
    );
}

/// `keefast-agent store <reference>` as an Agent runs it, with `value` piped in.
fn store_with_token(url: &str, token: &str, reference: &str, value: &str) -> Output {
    let mut child = Command::new(AGENT)
        .args(["store", reference])
        .env("KEEFAST_AGENT_URL", url)
        .env("KEEFAST_AGENT_TOKEN", token)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(value.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn store_saves_a_piped_value_no_tool_call_returned_and_refuses_other_subgroups() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let (mut workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_000));
    let root = workspace.readable_vault(vault).unwrap().vault().root().id();
    let agents = workspace.create_group(vault, root, "Agents").unwrap();
    let github = workspace.create_group(vault, agents, "GitHub").unwrap();
    workspace.set_agent_group(vault, agents).unwrap();
    let agent_x = workspace
        .create_agent_pairing(vault, "Agent-x", vec![github], true)
        .unwrap();
    let fields = EntryFields {
        title: "token".to_owned(),
        password: SecretString::from("ghp_the-real-token-value"),
        ..EntryFields::default()
    };
    workspace.create_entry(vault, github, &fields).unwrap();
    workspace.save_vault(vault).unwrap();
    drop(workspace);
    let token = agent_x.token.to_string();
    let served = serve(&file);
    run(&served.socket, &["unlock"], &format!("{PASSWORD}\n"));
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();

    // As `mint-token | keefast-agent store Agents/Agent-x/new#token` would pipe it, line break and all.
    let stored = store_with_token(
        &url,
        &token,
        "Agents/Agent-x/new#token",
        "kf_minted-value\n",
    );
    let outside = store_with_token(
        &url,
        &token,
        "Agents/GitHub/token#password",
        "overwritten\n",
    );
    let log = run(&served.socket, &["log"], "");
    run(&served.socket, &["lock"], "");

    assert!(stored.status.success(), "{}", text(&stored));
    assert!(
        text(&stored).contains("Agents/Agent-x/new"),
        "{}",
        text(&stored)
    );
    assert!(
        !text(&stored).contains("kf_minted-value"),
        "{}",
        text(&stored)
    );
    assert!(!outside.status.success(), "{}", text(&outside));
    assert!(
        text(&outside).contains("own subgroup"),
        "{}",
        text(&outside)
    );
    let log = text(&log);
    assert!(log.contains("Agent-x  store new"), "{log}");
    assert!(log.contains("field token  allowed"), "{log}");
    assert!(log.contains("field password  denied"), "{log}");
    assert!(!log.contains("kf_minted-value"), "{log}");
    // The Vault file the host saved has the value, and GitHub/token as it was.
    let (workspace, vault) = file.open(&FakeClock::at_unix_seconds(1_900_000_200));
    let open = workspace.readable_vault(vault).unwrap().vault();
    let field = |title: &str| {
        open.root()
            .all_entries()
            .find(|entry| entry.title() == title)
            .unwrap()
            .clone()
    };
    let new = field("new");
    let minted = new
        .custom_fields()
        .iter()
        .find(|custom| custom.name == "token")
        .unwrap();
    assert_eq!(
        secrecy::ExposeSecret::expose_secret(&minted.value),
        "kf_minted-value"
    );
    assert_eq!(
        secrecy::ExposeSecret::expose_secret(field("token").password()),
        "ghp_the-real-token-value"
    );
}

/// Asks the host Agents reach at `url` for a pairing, as `keefast-agent connect` does: the
/// status it answers.
fn ask_for_a_pairing(url: &str) -> u16 {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build(),
    );
    let challenge = keefast_agent::pairing_request::challenge_of("verifier");
    agent
        .post(url.replace("/mcp", "/connect/requests"))
        .header("Content-Type", "application/json")
        .send(format!(r#"{{"tool":"cursor","challenge":"{challenge}"}}"#))
        .unwrap()
        .status()
        .as_u16()
}

#[test]
fn serve_with_no_pairing_requests_takes_none() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let taking = serve(&file);
    let not_taking = serve_with_flags(&file, &["--no-pairing-requests"]);
    let url = |served: &Serve| served.url.recv_timeout(Duration::from_secs(10)).unwrap();

    // Locked, a host that takes them refuses one for now; the other has no such address.
    assert_eq!(ask_for_a_pairing(&url(&taking)), 503);
    assert_eq!(ask_for_a_pairing(&url(&not_taking)), 404);
}

#[test]
fn serve_writes_the_pairing_requests_it_counted_when_it_is_stopped() {
    let file = VaultFile::from_fixture(KEEPASSXC_KDBX4);
    let mut served = serve(&file);
    let url = served.url.recv_timeout(Duration::from_secs(10)).unwrap();
    for _ in 0..3 {
        assert_eq!(ask_for_a_pairing(&url), 503);
    }

    let pid = i32::try_from(served.child.id()).unwrap();
    // SAFETY: a signal to the child this test started.
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let status = served.child.wait().unwrap();

    assert!(status.success(), "{status:?}");
    let log = std::fs::read_to_string(served._dir.path().join("state/audit.log")).unwrap();
    let counted: u64 = log
        .lines()
        .filter_map(|line| {
            let record: serde_json::Value = serde_json::from_str(line).ok()?;
            let reason = record["reason"].as_str()?;
            let (count, rest) = reason.split_once(' ')?;
            rest.contains("refused or left unanswered")
                .then(|| count.parse::<u64>().unwrap())
        })
        .sum();
    assert_eq!(counted, 3, "{log}");
}
