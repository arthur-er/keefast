//! `keefast-agent`: the Headless host and the commands its operator runs (ADR 0012).
//!
//! ```text
//! keefast-agent serve --vault <path | dropbox:/path> [--listen <address:port>]
//!                     [--tls-cert <path> --tls-key <path>] [--admin-socket <path>]
//!                     [--admin-group <group>] [--state-dir <dir>]
//!                     [--unattended-key-file <path>] [--unattended-password]
//!                     [--log-max-size <size>] [--log-keep <n>] [--no-pairing-requests]
//! keefast-agent unlock [--key-file <path>] [--no-password] [--remember] [--admin-socket <path>]
//! keefast-agent lock [--admin-socket <path>]
//! keefast-agent status [--admin-socket <path>]
//! keefast-agent pairing add <name> [--read <group path>]... [--whole-vault] [--write]
//!                       [--agent-group <path>] [--admin-socket <path>]
//! keefast-agent pairing add --gateway <name> [--read <group path>]... [--whole-vault] [--write]
//!                       [--agent-group <path>] [--admin-socket <path>]
//! keefast-agent pairing approve <code> [--name <name>] [--read <subgroup>]... [--write]
//!                        [--admin-socket <path>]
//! keefast-agent pairing list [--admin-socket <path>]
//! keefast-agent pairing revoke <name or id> [--admin-socket <path>]
//! keefast-agent pairing rename <name or id> <new name> [--admin-socket <path>]
//! keefast-agent pairing approver <name> [--admin-socket <path>]
//! keefast-agent pairing approvers [--admin-socket <path>]
//! keefast-agent pairing revoke-approver <name> [--admin-socket <path>]
//! keefast-agent log [--lines <n>] [--admin-socket <path>]
//! keefast-agent mcp
//! keefast-agent connect <tool> --host <url> [--ca <path>] [--name <name>]
//! keefast-agent run --env NAME=<Secret reference>... -- <program> [args...]
//! keefast-agent store <Secret reference>#<field> < value
//! ```
//!
//! docs/headless-host.md is the operator's guide.

use std::process::ExitCode;

const USAGE: &str = "\
keefast-agent: serve a keefast Vault to Agents, and look after it

usage:
  keefast-agent mcp
      An MCP server on standard input and output, for an Agent on the same machine as the
      keefast desktop app: it relays the Agent's calls to the app, which must be running and
      unlocked. Give it the Agent pairing's token in $KEEFAST_AGENT_TOKEN. Configure it in the
      Agent, such as `claude mcp add keefast --env KEEFAST_AGENT_TOKEN=kfa_... --
      keefast-agent mcp`.

  keefast-agent connect <tool> --host <url> [--ca <path>] [--name <name>]
      Connects an AI tool on this machine to the Headless host at <url>: asks the host for an
      Agent pairing, shows a code, and once you approve the request with that code on a
      desktop keefast that approves for the host, choosing what the tool reaches and whether it
      works unattended there, writes the tool's MCP config with the host's /mcp address and the
      pairing's token. <tool> is claude-code, codex, cursor, vscode or gemini-cli. The config is
      checked first and backed up before it changes; nothing is written if the request is
      denied, expires or no Approver is online. --name names the pairing (the tool's name
      otherwise). For a host with a self-signed certificate or its own CA, --ca names that
      certificate's PEM file; --host and --ca default to $KEEFAST_AGENT_URL and
      $KEEFAST_AGENT_CA.

  keefast-agent run --env NAME=<Secret reference>... -- <program> [args...]
      Runs <program> with the secrets the Secret references name in its environment, such as
      `run --env GH_TOKEN=Dev/GitHub/token#password -- gh auth status`, and redacts them from
      its output. A reference is an Entry's UUID, or its path from the Vault's root Group. It reaches keefast at $KEEFAST_AGENT_URL with the Agent pairing's token in
      $KEEFAST_AGENT_TOKEN; without $KEEFAST_AGENT_URL, the desktop app on this machine. For a
      host with a self-signed certificate or its own CA, set $KEEFAST_AGENT_CA to that
      certificate's PEM file. It exits with the program's exit code, or 125 if keefast refused
      or couldn't be reached.

  keefast-agent store <Secret reference>#<field>
      Saves the value on its input to that field of an Entry in the Agent pairing's own
      subgroup, creating the Entry if needed, such as `mint-token | keefast-agent store
      Agents/claude/new#token`. The one line break ending the value is dropped. keefast answers with
      the Entry's Secret reference, never the value. The pairing needs the right to create
      Entries. It reaches keefast as run does.

  keefast-agent serve --vault <path | dropbox:/path> [--listen <address:port>]
                      [--tls-cert <path> --tls-key <path>] [--admin-socket <path>]
                      [--admin-group <group>] [--state-dir <dir>]
                      [--unattended-key-file <path>] [--unattended-password]
                      [--log-max-size <size>] [--log-keep <n>] [--no-pairing-requests]
      Serves the Vault file as a Headless host. It starts locked: unlock it with
      `keefast-agent unlock`. Agents reach its MCP endpoint, /mcp, at --listen (127.0.0.1:7807
      by default) with an Agent pairing's token; an address other machines can reach needs
      TLS, from the PEM files --tls-cert and --tls-key. The admin socket is open only to this
      user, or also to --admin-group. With --unattended-key-file or --unattended-password it unlocks by itself
      at startup, from that Key file and the password `unlock --remember` kept in the OS secret
      store, and the Vault loses its protection at rest. The audit log, audit.log in
      --state-dir, is rotated when it would grow past --log-max-size (4M by default; K, M and G
      suffixes), keeping --log-keep older files (4 by default; 0 keeps none).
      --no-pairing-requests turns off pairing requests: `keefast-agent connect` from another
      machine then hears that this host doesn't take them.

  keefast-agent unlock [--key-file <path>] [--no-password] [--remember] [--admin-socket <path>]
      Unlocks the Headless host with the Master key: the password, read from the terminal
      (or a line of input), and the Key file, if it has one. --no-password unlocks with the Key
      file alone. --remember keeps the password in the host's OS secret store for
      --unattended-password.

  keefast-agent lock [--admin-socket <path>]
      Locks the Headless host, saving its unsaved changes first. If they can't be saved, it
      fails, and the host stays locking until a save goes through, or `unlock` calls the lock
      off.

  keefast-agent status [--admin-socket <path>]
      Says whether the Headless host is locked.

  keefast-agent pairing add <name> [--read <group path>]... [--whole-vault] [--write]
                            [--agent-group <path>] [--admin-socket <path>]
      Pairs an Agent with the unlocked Vault: makes its subgroup <name> of the Agent group and
      prints its bearer token, once. Its scope is its own subgroup and each --read Group, by
      its path from the root Group, such as Dev/GitHub, with their subgroups; --whole-vault
      (or --read /) gives it every Group, never the Recycle Bin. --write lets it create
      Entries in its own subgroup. If the Vault has no Agent group yet, --agent-group makes
      the Group at that path (such as Agents) the Agent group. (`pairing create`, --reads and
      --can-create are the same.)

  keefast-agent pairing add --gateway <name> [--read <group path>]... [--whole-vault] [--write]
                            [--agent-group <path>] [--admin-socket <path>]
      Pairs a gateway, such as agentes-chat, as add does an Agent. Its token reaches only the
      gateway API, /gateway/v1/, which lists the logins and keys in its scope and hands their
      values to the gateway without asking. --write lets it create and change logins in its
      own subgroup.

  keefast-agent pairing approve <code> [--name <name>] [--read <subgroup>]... [--write]
                                [--admin-socket <path>]
      Approves an MCP client pairing by OAuth, whose consent page shows <code>: makes its
      Agent pairing, called <name> or else as the client calls itself, with its subgroup of
      the Agent group, reading each --read subgroup too. --write lets it create Entries in its
      own subgroup. The page then sends the browser back to the client, which gets its
      tokens. A client paired already is just let in again. (--reads and --can-create are the
      same.)

  keefast-agent pairing list [--admin-socket <path>]
      Lists the Vault's Agent and Gateway pairings, with their ids, and says which a Merge
      left needing a new subgroup or a new name.

  keefast-agent pairing revoke <name or id> [--admin-socket <path>]
      Revokes an Agent or Gateway pairing: its token stops working at once. Its subgroup
      stays. Where two pairings share the name, give the id `pairing list` shows.

  keefast-agent pairing rename <name or id> <new name> [--admin-socket <path>]
      Renames a pairing a Merge left needing a new subgroup or a new name, as `pairing list`
      says: two copies of the Vault each paired into one Group, or under one name, and the
      pairing made first keeps it. One that needs a new subgroup also gets the subgroup
      <new name> of the Agent group, a free one there by that name or a new one, and loses its
      Standing approvals and remembered decisions in the Group it leaves. Its token and scope
      stay.

  keefast-agent pairing approver <name> [--admin-socket <path>]
      Pairs a desktop keefast as an Approver called <name>, which shows the prompts for uses
      no Agent access decision answers, and prints its token, once. Add the host in keefast's
      Settings → Agent hosts with its address and this token. Works while the Vault is locked.

  keefast-agent pairing approvers [--admin-socket <path>]
      Lists the Approvers paired with the Headless host.

  keefast-agent pairing revoke-approver <name> [--admin-socket <path>]
      Unpairs an Approver: its token stops working.

  keefast-agent dropbox connect
      Connects the Dropbox account `serve --vault dropbox:/<path>` opens its Vault file from.
      It prints a Dropbox page to open in a browser on any machine, and reads the code that
      page shows. The tokens go to this user's OS secret store (the Secret Service on Linux),
      so run it as the user `serve` runs as; a system service without a Secret Service can't
      use Dropbox.

  keefast-agent log [--lines <n>] [--admin-socket <path>]
      Shows the Headless host's audit log: what each Agent pairing listed and used, when, and
      whether it was allowed. The last 50 records, or <n>.

The admin socket is $KEEFAST_AGENT_ADMIN_SOCKET, or else $XDG_RUNTIME_DIR/keefast/agent-admin.sock.
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => {
            print!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some("mcp") => mcp(&args[1..]),
        Some("connect") => connect(&args[1..]),
        Some("run") => run(&args[1..]),
        Some("store") => store(&args[1..]),
        #[cfg(unix)]
        Some(
            command @ ("serve" | "unlock" | "lock" | "status" | "pairing" | "log" | "dropbox"),
        ) => match operator::run(command, &args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("keefast-agent: {error}");
                ExitCode::FAILURE
            }
        },
        #[cfg(not(unix))]
        Some("serve" | "unlock" | "lock" | "status" | "pairing" | "log" | "dropbox") => {
            eprintln!("keefast-agent: the Headless host runs only on Linux and other unix systems");
            ExitCode::FAILURE
        }
        Some(other) => {
            eprintln!("keefast-agent: unknown command {other}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// `keefast-agent mcp`: the MCP tools on stdio, answered by the desktop app. Only errors go to
/// stderr; stdout is the MCP client's.
fn mcp(args: &[String]) -> ExitCode {
    use std::sync::Arc;

    use keefast_agent::local::DesktopApp;
    use zeroize::Zeroizing;

    let served = (|| {
        if let Some(arg) = args.first() {
            return Err(format!("mcp takes no arguments, not {arg}"));
        }
        let token = std::env::var("KEEFAST_AGENT_TOKEN")
            .ok()
            .filter(|token| !token.is_empty())
            .ok_or("KEEFAST_AGENT_TOKEN isn't set: set it to the Agent pairing's token")?;
        let app = DesktopApp::from_env()
            .map_err(|error| format!("the keefast desktop app can't be reached: {error}"))?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| format!("can't start: {error}"))?;
        runtime.block_on(keefast_agent::serve::serve_stdio(
            Arc::new(app),
            Zeroizing::new(token),
        ))
    })();
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("keefast-agent: {error}");
            ExitCode::FAILURE
        }
    }
}

/// `keefast-agent connect`: on any machine, as it only reaches a Headless host over HTTPS.
fn connect(args: &[String]) -> ExitCode {
    match connect_tool(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("keefast-agent: {error}");
            ExitCode::FAILURE
        }
    }
}

fn connect_tool(args: &[String]) -> Result<(), String> {
    use keefast_agent::connect::{Home, Replaced, Shell, Tool};
    use keefast_agent::pairing_request_client::{
        RemoteConnectError, RemoteHost, RequestError, connect_tool,
    };

    const NOTHING: &str = "Nothing was written.";
    let mut tool = None;
    let mut host = std::env::var("KEEFAST_AGENT_URL")
        .ok()
        .filter(|url| !url.is_empty());
    let mut ca = std::env::var_os("KEEFAST_AGENT_CA")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from);
    let mut name = String::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = || {
            iter.next()
                .cloned()
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        match arg.as_str() {
            "--host" => host = Some(value()?),
            "--ca" => ca = Some(std::path::PathBuf::from(value()?)),
            "--name" => name = value()?,
            flag if flag.starts_with('-') => {
                return Err(format!("unknown option {flag}: see keefast-agent --help"));
            }
            id if tool.is_none() => tool = Some(id.to_owned()),
            extra => return Err(format!("connect takes one tool, not also {extra}")),
        }
    }
    let ids = || {
        Tool::ALL
            .into_iter()
            .filter(|tool| tool.reaches_headless_host())
            .map(Tool::id)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let tool = tool.ok_or_else(|| format!("connect needs a tool: one of {}", ids()))?;
    let tool = Tool::from_id(&tool)
        .ok_or_else(|| format!("keefast can't connect {tool}: give one of {}", ids()))?;
    let host = host.ok_or("connect needs the Headless host's address: --host https://…")?;
    let mut remote = RemoteHost::at(&host)?;
    let ca = match ca {
        None => None,
        Some(path) => {
            let pem = std::fs::read_to_string(&path).map_err(|error| {
                format!(
                    "the CA certificate {} can't be read: {error}",
                    path.display()
                )
            })?;
            remote = remote
                .trusting(&pem)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            // The tool's shell reads it from wherever it runs.
            Some(std::path::absolute(&path).unwrap_or(path))
        }
    };
    let home = Home::for_current_user().ok_or("keefast can't find your home directory")?;
    let connected = connect_tool(&home, tool, &remote, ca, &name, &mut |request| {
        println!("Code: {}", request.code);
        println!(
            "Type this code into keefast on a desktop that approves for {host} to approve the \
             request: nobody else is told it. It waits {} seconds.",
            request.seconds_left
        );
    });
    let connected = match connected {
        Ok(connected) => connected,
        Err(RemoteConnectError::Config(error)) => {
            return Err(format!("{error}. Nothing was asked of the host."));
        }
        Err(RemoteConnectError::Request(error)) => {
            let hint = match error {
                RequestError::Expired => " Connect again, and approve it on your Approver sooner.",
                _ => "",
            };
            return Err(format!("{error}.{hint} {NOTHING}"));
        }
        Err(RemoteConnectError::Write(error)) => {
            return Err(format!(
                "{error}. The request was approved, but the host makes the pairing only once the \
                 config holds its token, so none was made. {NOTHING}"
            ));
        }
        Err(
            error @ (RemoteConnectError::Unconfirmed { .. } | RemoteConnectError::Unknown { .. }),
        ) => {
            return Err(error.to_string());
        }
    };
    let written = &connected.connected;
    println!(
        "Connected {} to {host} as the Agent pairing “{}”.",
        tool.name(),
        connected.pairing
    );
    if written.written == written.config {
        println!(
            "keefast wrote its keefast server into {}.",
            written.config.display()
        );
    } else {
        println!(
            "keefast wrote its keefast server into {}, a link to {}, where the token now is.",
            written.config.display(),
            written.written.display()
        );
    }
    if !written.backups.is_empty() {
        let backups: Vec<String> = written
            .backups
            .iter()
            .map(|backup| backup.display().to_string())
            .collect();
        println!("What it held before is in {}.", backups.join(", "));
    }
    match &written.shell {
        Shell::Given { file } => println!(
            "Its shell gets KEEFAST_AGENT_TOKEN and KEEFAST_AGENT_URL from {}, for keefast-agent \
             run and store.",
            file.display()
        ),
        Shell::NotGiven { reason } => println!(
            "Its shell doesn't get KEEFAST_AGENT_TOKEN: {reason} For keefast-agent run and store, \
             set it, and KEEFAST_AGENT_URL, yourself."
        ),
    }
    for note in &written.notes {
        println!("{note}");
    }
    match (&written.replaced, &connected.replaced) {
        (Replaced::Token(_), Some(old)) => println!(
            "Its config held the token of the Agent pairing “{old}” on {host}, which is still \
             there beside “{}”, its token now only in the backup. If nothing else uses it, revoke \
             it: `keefast-agent pairing revoke \"{old}\"` on the host, or in the Vault's settings.",
            connected.pairing
        ),
        (Replaced::Token(_), None) => println!(
            "Its config held another keefast server, whose token is no Agent pairing of {host}: \
             if it was a pairing elsewhere, that pairing still exists, its token now only in the \
             backup. Revoke it where it was made if nothing else uses it."
        ),
        (Replaced::WithoutToken, _) => {
            println!("Its config held another keefast server, with no token: it was replaced.");
        }
        (Replaced::Nothing, _) => {}
    }
    println!(
        "Restart {}, or reload its MCP servers, for it to see keefast.",
        tool.name()
    );
    Ok(())
}

/// `keefast-agent run`: on Linux and Windows alike.
fn run(args: &[String]) -> ExitCode {
    use keefast_agent::run::{self, Connection, FAILED, RunArgs};

    let ran = RunArgs::parse(args).and_then(|args| {
        let connection = Connection::from_env()?;
        run::run(&args, &connection)
    });
    match ran {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("keefast-agent: {error}");
            ExitCode::from(FAILED)
        }
    }
}

fn store(args: &[String]) -> ExitCode {
    use keefast_agent::run::Connection;
    use keefast_agent::store;

    let stored = store::parse(args).and_then(|reference| {
        let connection = Connection::from_env()?;
        let value = store::read_value(std::io::stdin().lock())?;
        let written = store::store(&connection, &reference, value)?;
        Ok((reference, written))
    });
    match stored {
        Ok((reference, written)) => {
            let field = reference.rsplit_once('#').map_or("", |(_, field)| field);
            let how = if written.created {
                "a new Entry"
            } else {
                "the Entry"
            };
            println!(
                "Saved to {how} {}, field {field}. Its UUID is {}: use {}#{field} to refer to it.",
                written.reference.path, written.reference.uuid, written.reference.path
            );
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("keefast-agent: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(unix)]
mod operator {
    use std::io::{self, BufRead, IsTerminal, Write};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use keefast_agent::admin::{
        self, AdminGroup, AdminReply, AdminRequest, AdminSocket, PairingCreate, PairingSummary,
    };
    use keefast_agent::audit::parse_log_size;
    use keefast_agent::host::{
        HeadlessHost, HostConfig, HostState, PairingChoice, UnattendedUnlock, describe,
        parse_location,
    };
    use keefast_agent::listen::{DEFAULT_LISTEN, Listen};
    use keefast_agent::oauth::OAuthServer;
    use keefast_agent::serve::McpEndpoint;
    use keefast_agent::{
        ApproverCredentials, ApproverHub, AuditLog, AuditOutcome, AuditRecord, PairingKind,
        WHOLE_VAULT,
    };
    use keefast_workspace::{
        Dropbox, DropboxConfig, FileVaultCache, LocalStorage, OsSecretStore, VaultLocation,
        Workspace,
    };
    use zeroize::Zeroizing;

    /// The command line after the command: flags, some with a value.
    struct Flags(Vec<String>);

    impl Flags {
        fn new(args: &[String], known: &[&str], with_value: &[&str]) -> Result<Self, String> {
            let mut iter = args.iter();
            while let Some(arg) = iter.next() {
                if with_value.contains(&arg.as_str()) {
                    iter.next().ok_or(format!("{arg} needs a value"))?;
                } else if !known.contains(&arg.as_str()) {
                    return Err(format!("unknown option {arg}: see keefast-agent --help"));
                }
            }
            Ok(Self(args.to_vec()))
        }

        /// Every value given for `name`, which may be repeated.
        fn values(&self, name: &str) -> Vec<String> {
            self.0
                .windows(2)
                .filter(|pair| pair[0] == name)
                .map(|pair| pair[1].clone())
                .collect()
        }

        fn value(&self, name: &str) -> Option<&str> {
            let at = self.0.iter().position(|arg| arg == name)?;
            self.0.get(at + 1).map(String::as_str)
        }

        fn has(&self, name: &str) -> bool {
            self.0.iter().any(|arg| arg == name)
        }

        fn admin_socket(&self) -> Result<PathBuf, String> {
            if let Some(path) = self.value("--admin-socket") {
                return Ok(PathBuf::from(path));
            }
            if let Some(path) = std::env::var_os("KEEFAST_AGENT_ADMIN_SOCKET") {
                return Ok(PathBuf::from(path));
            }
            // Never a shared directory such as /tmp (ADR 0004 update 2026-10-28).
            let dir = dirs::runtime_dir().ok_or(
                "there is no runtime directory (XDG_RUNTIME_DIR): name the admin socket \
                 with --admin-socket",
            )?;
            Ok(dir.join("keefast").join("agent-admin.sock"))
        }
    }

    pub fn run(command: &str, args: &[String]) -> Result<(), String> {
        match command {
            "serve" => serve(&Flags::new(
                args,
                &["--unattended-password", "--no-pairing-requests"],
                &[
                    "--vault",
                    "--listen",
                    "--tls-cert",
                    "--tls-key",
                    "--admin-socket",
                    "--admin-group",
                    "--state-dir",
                    "--unattended-key-file",
                    "--log-max-size",
                    "--log-keep",
                ],
            )?),
            "unlock" => unlock(&Flags::new(
                args,
                &["--no-password", "--remember"],
                &["--key-file", "--admin-socket"],
            )?),
            "pairing" => pairing(args),
            "dropbox" => dropbox(args),
            "log" => {
                let flags = Flags::new(args, &[], &["--lines", "--admin-socket"])?;
                let lines = match flags.value("--lines") {
                    Some(lines) => lines
                        .parse()
                        .map_err(|_| format!("--lines {lines}: give a number"))?,
                    None => 50,
                };
                show(ask(&flags, &AdminRequest::Log { lines })?, "")
            }
            "lock" => {
                let flags = Flags::new(args, &[], &["--admin-socket"])?;
                show(ask(&flags, &AdminRequest::Lock)?, "the Vault is locked")
            }
            _ => {
                let flags = Flags::new(args, &[], &["--admin-socket"])?;
                show(ask(&flags, &AdminRequest::Status)?, "")
            }
        }
    }

    fn serve(flags: &Flags) -> Result<(), String> {
        let vault = flags.value("--vault").ok_or("serve needs --vault")?;
        let location = parse_location(vault);
        // Checked before anything else, so a host that would hand out tokens in the clear
        // never starts.
        let listen = Listen::new(
            flags.value("--listen").unwrap_or(DEFAULT_LISTEN),
            flags.value("--tls-cert").map(PathBuf::from),
            flags.value("--tls-key").map(PathBuf::from),
        )
        .map_err(|error| error.to_string())?;
        let state_dir = match flags.value("--state-dir") {
            Some(dir) => PathBuf::from(dir),
            None => dirs::state_dir()
                .or_else(dirs::data_local_dir)
                .ok_or("there is no state directory: name one with --state-dir")?
                .join("keefast-agent"),
        };
        let log_max_size = match flags.value("--log-max-size") {
            Some(size) => {
                parse_log_size(size).map_err(|error| format!("--log-max-size {error}"))?
            }
            None => AuditLog::MAX_BYTES,
        };
        let log_keep = match flags.value("--log-keep") {
            Some(keep) => keep
                .parse()
                .map_err(|_| format!("--log-keep {keep}: give a number of files"))?,
            None => AuditLog::KEEP,
        };
        let workspace = workspace(&location, &state_dir)?;
        let unattended = (flags.has("--unattended-password")
            || flags.value("--unattended-key-file").is_some())
        .then(|| UnattendedUnlock {
            key_file: flags.value("--unattended-key-file").map(PathBuf::from),
            password: flags.has("--unattended-password"),
        });
        let group = flags
            .value("--admin-group")
            .map(AdminGroup::named)
            .transpose()
            .map_err(|error| format!("--admin-group: {error}"))?;
        let socket_path = flags.admin_socket()?;
        // Bound first, so a second host for the same socket stops before it unlocks anything.
        let socket = AdminSocket::bind(&socket_path, group)
            .map_err(|error| format!("can't listen at {}: {error}", socket_path.display()))?;
        let approver_credentials = ApproverCredentials::open(state_dir.join("approvers.json"))
            .map_err(|error| error.to_string())?;
        let oauth =
            OAuthServer::open(state_dir.join("oauth.json")).map_err(|error| error.to_string())?;
        let (host, warnings) = HeadlessHost::start(
            workspace,
            HostConfig {
                location: location.clone(),
                unattended,
                secret_store: Arc::new(OsSecretStore),
                audit_log: Arc::new(AuditLog::with_limits(
                    state_dir.join("audit.log"),
                    log_max_size,
                    log_keep,
                )),
                approvers: ApproverHub::new(),
                approver_credentials,
                oauth,
                pairing_requests: !flags.has("--no-pairing-requests"),
            },
        );
        for warning in warnings {
            eprintln!("keefast-agent: warning: {warning}");
        }
        let state = host.status().state;
        // The MCP endpoint runs on Tokio; the rest of the host on plain threads, as the
        // workspace is synchronous.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|error| format!("can't start the MCP endpoint: {error}"))?;
        let endpoint = runtime
            .block_on(McpEndpoint::start(Arc::clone(&host), &listen))
            .map_err(|error| error.to_string())?;
        socket.serve(Arc::clone(&host));
        eprintln!(
            "keefast-agent: serving {}, {}; admin socket {}; Agents connect to {}",
            describe(&location),
            match state {
                HostState::Unlocked => "unlocked",
                _ => "locked until `keefast-agent unlock`",
            },
            socket_path.display(),
            endpoint.url(),
        );
        // What is counted is written when the hour is up, whatever happens on the host.
        let ticking = Arc::clone(&host);
        runtime.spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(60));
            loop {
                every.tick().await;
                let host = Arc::clone(&ticking);
                let _ = tokio::task::spawn_blocking(move || host.write_due_counts()).await;
            }
        });
        runtime.block_on(stopped());
        // Not lost with the process.
        host.write_counts();
        eprintln!("keefast-agent: stopped");
        runtime.shutdown_background();
        Ok(())
    }

    /// Until the host is told to stop: Ctrl-C, or SIGTERM as a service manager sends.
    async fn stopped() {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            if let Ok(mut terminate) = signal(SignalKind::terminate()) {
                tokio::select! {
                    _ = terminate.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
                return;
            }
        }
        let _ = tokio::signal::ctrl_c().await;
    }

    fn pairing(args: &[String]) -> Result<(), String> {
        let (action, rest) = args.split_first().ok_or(
            "pairing needs add, approve, list, revoke, rename, approver, approvers or \
             revoke-approver: see keefast-agent --help",
        )?;
        match action.as_str() {
            // `create` is the name `add` had before Gateway pairings.
            "add" | "create" => {
                let named = rest.first().filter(|name| !name.starts_with("--"));
                let flags = Flags::new(
                    &rest[usize::from(named.is_some())..],
                    &["--write", "--can-create", "--whole-vault"],
                    &[
                        "--gateway",
                        "--read",
                        "--reads",
                        "--agent-group",
                        "--admin-socket",
                    ],
                )?;
                let (name, kind) = match (flags.value("--gateway"), named) {
                    (Some(name), None) => (name.to_owned(), PairingKind::Gateway),
                    (None, Some(name)) => (name.clone(), PairingKind::Agent),
                    (Some(_), Some(_)) => {
                        return Err("pairing add takes the name of an Agent pairing, or \
                                    --gateway and a Gateway pairing's name, not both"
                            .to_owned());
                    }
                    (None, None) => {
                        return Err("pairing add needs the pairing's name, or --gateway and \
                                    its name"
                            .to_owned());
                    }
                };
                let mut reads = flags.values("--read");
                reads.extend(flags.values("--reads"));
                if flags.has("--whole-vault") {
                    reads.push(WHOLE_VAULT.to_owned());
                }
                let request = AdminRequest::PairingCreate(PairingCreate {
                    name,
                    reads,
                    can_create: flags.has("--write") || flags.has("--can-create"),
                    agent_group: flags.value("--agent-group").map(str::to_owned),
                    kind,
                });
                match ask(&flags, &request)? {
                    AdminReply::PairingCreated { pairing, token } => {
                        let give = match pairing.kind {
                            PairingKind::Agent => {
                                "Give it to the Agent as `Authorization: Bearer <token>`."
                            }
                            PairingKind::Gateway => {
                                "Give it to the gateway, such as agentes-chat's keefast source, \
                                 with this host's address."
                            }
                        };
                        eprintln!(
                            "Paired {}. Its token is below; it isn't shown again. {give}",
                            describe_pairing(&pairing)
                        );
                        println!("{}", token.0.as_str());
                        Ok(())
                    }
                    other => show(other, ""),
                }
            }
            "approve" => {
                let (code, rest) = rest
                    .split_first()
                    .filter(|(code, _)| !code.starts_with("--"))
                    .ok_or("pairing approve needs the code the consent page shows")?;
                let flags = Flags::new(
                    rest,
                    &["--write", "--can-create"],
                    &["--name", "--read", "--reads", "--admin-socket"],
                )?;
                let mut reads = flags.values("--read");
                reads.extend(flags.values("--reads"));
                let request = AdminRequest::PairingApprove {
                    code: code.clone(),
                    pairing: PairingChoice {
                        name: flags.value("--name").unwrap_or_default().to_owned(),
                        reads,
                        can_create: flags.has("--write") || flags.has("--can-create"),
                    },
                };
                show(ask(&flags, &request)?, "")
            }
            "list" => {
                let flags = Flags::new(rest, &[], &["--admin-socket"])?;
                show(ask(&flags, &AdminRequest::PairingList)?, "")
            }
            "revoke" => {
                let (name, rest) = rest
                    .split_first()
                    .filter(|(name, _)| !name.starts_with("--"))
                    .ok_or("pairing revoke needs the pairing's name, or its id")?;
                let flags = Flags::new(rest, &[], &["--admin-socket"])?;
                let request = AdminRequest::PairingRevoke { name: name.clone() };
                show(ask(&flags, &request)?, &format!("revoked {name}"))
            }
            "rename" => {
                let [pairing, name, rest @ ..] = rest else {
                    return Err(
                        "pairing rename needs the pairing's name or id, then its new name"
                            .to_owned(),
                    );
                };
                if pairing.starts_with("--") || name.starts_with("--") {
                    return Err(
                        "pairing rename needs the pairing's name or id, then its new name"
                            .to_owned(),
                    );
                }
                let flags = Flags::new(rest, &[], &["--admin-socket"])?;
                let request = AdminRequest::PairingRename {
                    pairing: pairing.clone(),
                    name: name.clone(),
                };
                show(
                    ask(&flags, &request)?,
                    &format!("renamed {pairing} to {name}"),
                )
            }
            "approver" => {
                let (name, rest) = rest
                    .split_first()
                    .filter(|(name, _)| !name.starts_with("--"))
                    .ok_or("pairing approver needs the Approver's name, such as laptop")?;
                let flags = Flags::new(rest, &[], &["--admin-socket"])?;
                match ask(&flags, &AdminRequest::ApproverPair { name: name.clone() })? {
                    AdminReply::ApproverPaired { approver, token } => {
                        eprintln!(
                            "Paired the Approver {}. Its token is below; it isn't shown again. In \
                             keefast on that desktop, add this host under Settings → Agent hosts, \
                             with the address Agents use and this token.",
                            approver.name
                        );
                        println!("{}", token.0.as_str());
                        Ok(())
                    }
                    other => show(other, ""),
                }
            }
            "approvers" => {
                let flags = Flags::new(rest, &[], &["--admin-socket"])?;
                show(ask(&flags, &AdminRequest::ApproverList)?, "")
            }
            "revoke-approver" => {
                let (name, rest) = rest
                    .split_first()
                    .filter(|(name, _)| !name.starts_with("--"))
                    .ok_or("pairing revoke-approver needs the Approver's name")?;
                let flags = Flags::new(rest, &[], &["--admin-socket"])?;
                let request = AdminRequest::ApproverRevoke { name: name.clone() };
                show(
                    ask(&flags, &request)?,
                    &format!("unpaired the Approver {name}"),
                )
            }
            other => Err(format!(
                "unknown pairing command {other}: it is add, approve, list, revoke, rename, \
                 approver, approvers or revoke-approver"
            )),
        }
    }

    fn describe_pairing(pairing: &PairingSummary) -> String {
        let mut text = match pairing.kind {
            PairingKind::Agent => format!("{}, an Agent pairing", pairing.name),
            PairingKind::Gateway => format!("{}, a Gateway pairing", pairing.name),
        };
        let reads: Vec<&str> = pairing
            .reads
            .iter()
            .map(|path| match path.as_str() {
                WHOLE_VAULT => "the whole Vault",
                path => path,
            })
            .collect();
        if !reads.is_empty() {
            text += &format!(", which also reads {}", reads.join(", "));
        }
        if pairing.can_create {
            text += match pairing.kind {
                PairingKind::Agent => ", and may create Entries",
                PairingKind::Gateway => ", and may create and change logins",
            };
        }
        text
    }

    /// The Workspace a Headless host opens its Vault file through: local files, and Dropbox
    /// when the Vault file is there, with its encrypted copy cached in the state directory.
    fn workspace(location: &VaultLocation, state_dir: &Path) -> Result<Workspace, String> {
        let workspace = Workspace::new(Arc::new(LocalStorage));
        let VaultLocation::Dropbox(_) = location else {
            return Ok(workspace);
        };
        let config = dropbox_config()
            .ok_or("a Dropbox Vault file needs a Dropbox app key in KEEFAST_DROPBOX_APP_KEY")?;
        Ok(workspace
            .with_dropbox(Arc::new(Dropbox::new(config, Arc::new(OsSecretStore))))
            .with_vault_cache(Arc::new(FileVaultCache::new(state_dir.join("cache")))))
    }

    /// `keefast-agent dropbox connect`: connects the Dropbox account a Headless host opens its
    /// Vault file from, on a server without a browser. The user opens Dropbox's page on any
    /// machine and types the code it shows here; the tokens go to this user's OS secret store,
    /// where `serve` finds them, as the desktop app keeps its own.
    fn dropbox(args: &[String]) -> Result<(), String> {
        if args.first().map(String::as_str) != Some("connect") {
            return Err("dropbox needs a command: keefast-agent dropbox connect".to_owned());
        }
        Flags::new(&args[1..], &[], &[])?;
        let config = dropbox_config()
            .ok_or("connecting Dropbox needs a Dropbox app key in KEEFAST_DROPBOX_APP_KEY")?;
        let dropbox = Dropbox::new(config, Arc::new(OsSecretStore));
        let authorization = dropbox
            .begin_connect_by_code()
            .map_err(|error| error.to_string())?;
        eprintln!(
            "Open this page in a browser, on any machine, let keefast in, and type the code \
             Dropbox shows:\n\n  {}\n",
            authorization.url()
        );
        eprint!("Code: ");
        let mut code = String::new();
        io::stdin()
            .lock()
            .read_line(&mut code)
            .map_err(|error| format!("can't read the code: {error}"))?;
        if code.trim().is_empty() {
            return Err("no code given: Dropbox isn't connected".to_owned());
        }
        let account = dropbox
            .finish_connect_with_code(&authorization, &code)
            .map_err(|error| format!("Dropbox didn't connect: {error}"))?;
        println!(
            "Dropbox is connected as {} ({}). Serve a Vault file from it with \
             --vault dropbox:/<path>.",
            account.name, account.email
        );
        Ok(())
    }

    /// The Dropbox app keefast connects as, as the desktop app finds it: the environment, or
    /// the key it was built with. The `KEEFAST_DROPBOX_*_URL` variables point at another
    /// Dropbox, such as the fake one.
    fn dropbox_config() -> Option<DropboxConfig> {
        let env = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let app_key = env("KEEFAST_DROPBOX_APP_KEY")
            .or_else(|| option_env!("KEEFAST_DROPBOX_APP_KEY").map(str::to_owned))
            .filter(|key| !key.is_empty())?;
        let mut config = DropboxConfig::new(app_key);
        if let Some(url) = env("KEEFAST_DROPBOX_API_URL") {
            config.api_url = url;
        }
        if let Some(url) = env("KEEFAST_DROPBOX_CONTENT_URL") {
            config.content_url = url;
        }
        Some(config)
    }

    fn unlock(flags: &Flags) -> Result<(), String> {
        let key_file = flags
            .value("--key-file")
            .map(|path| {
                std::fs::read(path)
                    .map(Zeroizing::new)
                    .map_err(|error| format!("can't read the Key file {path}: {error}"))
            })
            .transpose()?;
        let password = if flags.has("--no-password") {
            if key_file.is_none() {
                return Err("--no-password needs --key-file".to_owned());
            }
            Zeroizing::new(String::new())
        } else {
            read_password("Master password: ")
                .map_err(|error| format!("can't read the password: {error}"))?
        };
        let request = AdminRequest::unlock(
            &password,
            key_file.as_deref().map(Vec::as_slice),
            flags.has("--remember"),
        );
        show(ask(flags, &request)?, "the Vault is unlocked")
    }

    fn ask(flags: &Flags, request: &AdminRequest) -> Result<AdminReply, String> {
        let socket = flags.admin_socket()?;
        admin::send(&socket, request).map_err(|error| {
            format!(
                "can't reach the Headless host at {}: {error}. Is `keefast-agent serve` running, \
                 and may you open its admin socket?",
                socket.display()
            )
        })
    }

    /// Prints the host's status, after `done` if it is one, or fails with its error.
    fn show(reply: AdminReply, done: &str) -> Result<(), String> {
        match reply {
            AdminReply::Status(status) => {
                if !done.is_empty() {
                    println!("{done}");
                }
                let state = match status.state {
                    HostState::Locked => "locked",
                    HostState::Unlocked => "unlocked",
                    HostState::Locking => {
                        "locking: Agents are shut out, but unsaved changes couldn't be saved yet \
                         (`keefast-agent unlock` calls the lock off)"
                    }
                };
                println!("Vault: {}", status.vault);
                println!("State: {state}");
                println!(
                    "Unattended unlock: {}",
                    if status.unattended { "on" } else { "off" }
                );
                Ok(())
            }
            AdminReply::Pairings {
                agent_group,
                pairings,
            } => {
                if !done.is_empty() {
                    println!("{done}");
                }
                match agent_group {
                    Some(group) => println!("Agent group: {group}"),
                    None => println!("Agent group: none yet"),
                }
                if pairings.is_empty() {
                    println!("No Agent is paired.");
                }
                for pairing in &pairings {
                    println!("{}", describe_pairing(pairing));
                    if !pairing.id.is_empty() {
                        println!("  id {}", pairing.id);
                    }
                    if let Some(earlier) = &pairing.subgroup_held_by {
                        println!(
                            "  needs a new subgroup: {} (id {}), paired earlier, holds its own, \
                             so it reaches nothing there; `keefast-agent pairing rename {} \
                             <new name>` gives it one",
                            earlier.name, earlier.id, pairing.id
                        );
                    }
                    if let Some(earlier) = &pairing.name_held_by {
                        println!(
                            "  needs a new name: {} (id {}), paired earlier, has it; \
                             `keefast-agent pairing rename {} <new name>` gives it one",
                            earlier.name, earlier.id, pairing.id
                        );
                    }
                }
                Ok(())
            }
            AdminReply::Approvers { approvers } => {
                if !done.is_empty() {
                    println!("{done}");
                }
                if approvers.is_empty() {
                    println!("No Approver is paired.");
                }
                for approver in &approvers {
                    let since = keefast_core::Timestamp::from_unix_seconds(approver.created);
                    println!("{}, paired {}", approver.name, since.to_iso_8601());
                }
                Ok(())
            }
            AdminReply::ApproverPaired { approver, .. } => {
                println!("paired the Approver {}", approver.name);
                Ok(())
            }
            AdminReply::ConsentApproved {
                client,
                pairing,
                again,
            } => {
                if again {
                    println!("let {client} in again, as the Agent pairing {pairing}");
                } else {
                    println!("approved {client} as the Agent pairing {pairing}");
                }
                Ok(())
            }
            AdminReply::PairingCreated { pairing, .. } => {
                println!("paired {}", describe_pairing(&pairing));
                Ok(())
            }
            AdminReply::Log { records } => {
                if records.is_empty() {
                    println!("No Agent has used this Vault yet.");
                }
                for record in &records {
                    println!("{}", describe_record(record));
                }
                Ok(())
            }
            AdminReply::Error { message, .. } => Err(message),
        }
    }

    /// One line of the audit log: when, who, what, with what, and the outcome.
    fn describe_record(record: &AuditRecord) -> String {
        let time = keefast_core::Timestamp::from_unix_seconds(record.time).to_iso_8601();
        let mut line = format!("{time}  {}", record.pairing);
        if record.kind == PairingKind::Gateway {
            line += " (gateway)";
        }
        line += &format!("  {}", record.action);
        if let Some(entry) = &record.entry {
            line += &format!(" {} ({})", entry.title, entry.uuid);
        }
        if let Some(program) = &record.program {
            line += &format!(" with {program}");
        }
        if let Some(field) = &record.field {
            line += &format!(" field {field}");
        }
        if let Some(claim) = &record.claimed_for {
            let parts: Vec<String> = [
                ("agent", &claim.agent),
                ("person", &claim.person),
                ("run", &claim.run),
            ]
            .into_iter()
            .filter_map(|(name, part)| part.as_ref().map(|part| format!("{name} {part}")))
            .collect();
            line += &format!(" for {} (claimed, unverified)", parts.join(", "));
        }
        if let Some(tool) = &record.tool {
            line += &format!(" by {tool} (claimed, unverified)");
        }
        if let Some(source) = &record.source {
            line += &format!(" from {source}");
        }
        if let Some(approver) = &record.approver {
            line += &format!(" on the Approver {approver}");
        }
        line += match record.outcome {
            AuditOutcome::Allowed => "  allowed",
            AuditOutcome::Denied => "  denied",
        };
        // A use no one was asked about, allowed ahead of time: say by what, so it reads apart
        // from one answered at a prompt. One of an Entry marked Always ask says so beside its
        // prompt's answer, which the reason tells.
        match record.decided_by {
            Some(keefast_agent::DecidingRule::StandingApproval) => line += " by Standing approval",
            Some(keefast_agent::DecidingRule::AlwaysAsk) => line += " by Always ask",
            _ => {}
        }
        if let Some(reason) = &record.reason {
            line += &format!(": {reason}");
        }
        line
    }

    /// Reads a password from the terminal without showing it, or else a line of input.
    fn read_password(prompt: &str) -> io::Result<Zeroizing<String>> {
        let stdin = io::stdin();
        let terminal = stdin.is_terminal();
        let _echo_off = if terminal {
            eprint!("{prompt}");
            io::stderr().flush()?;
            Some(EchoOff::new()?)
        } else {
            None
        };
        let mut line = Zeroizing::new(String::new());
        stdin.lock().read_line(&mut line)?;
        if terminal {
            eprintln!();
        }
        let password = line.trim_end_matches(['\n', '\r']);
        Ok(Zeroizing::new(password.to_owned()))
    }

    /// The terminal not echoing what is typed, until dropped.
    struct EchoOff(libc::termios);

    impl EchoOff {
        fn new() -> io::Result<Self> {
            // SAFETY: termios is plain data, filled in by tcgetattr before it is used.
            let mut original: libc::termios = unsafe { std::mem::zeroed() };
            // SAFETY: stdin's descriptor, and a valid pointer.
            if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut original) } != 0 {
                return Err(io::Error::last_os_error());
            }
            let mut quiet = original;
            quiet.c_lflag &= !libc::ECHO;
            // SAFETY: as above.
            if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &quiet) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Self(original))
        }
    }

    impl Drop for EchoOff {
        fn drop(&mut self) {
            // SAFETY: restores what tcgetattr read.
            unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &self.0) };
        }
    }
}
