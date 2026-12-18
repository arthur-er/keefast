//! Connect (spec #213 seam 4): keefast written into, and taken out of, each AI tool's MCP
//! config inside a temporary home directory, against fixture configs taken from each tool's
//! documented format (`fixtures/connect/README.md`). What is asserted is what the tool would
//! read: its file, byte for byte where nothing of keefast's is in it.

use std::fs;
use std::path::{Path, PathBuf};

use keefast_agent::connect::{
    self, ConnectError, Home, KEPT_BACKUPS, Removal, Replaced, Shell, Target, Tool,
};
use serde_json::{Value, json};

const TOKEN: &str = "kfa_first-token-0123456789";
const OTHER_TOKEN: &str = "kfa_second-token-9876543210";

/// A temporary home directory, gone when dropped.
struct TempHome {
    dir: tempfile::TempDir,
    home: Home,
}

fn temp_home() -> TempHome {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path());
    // The command a config names is there: Connect never names one that isn't.
    fs::create_dir_all(dir.path().join("bin")).unwrap();
    fs::write(
        dir.path().join("bin").join("keefast-agent"),
        "keefast-agent",
    )
    .unwrap();
    TempHome { dir, home }
}

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/connect")
        .join(name);
    fs::read_to_string(path).unwrap()
}

/// The fixture for `tool`'s MCP config.
fn config_fixture(tool: Tool) -> String {
    fixture(match tool {
        Tool::ClaudeCode => "claude-code.claude.json",
        Tool::Codex => "codex.config.toml",
        Tool::Cursor => "cursor.mcp.json",
        Tool::VsCode => "vscode.mcp-config.json",
        Tool::GeminiCli => "gemini-cli.settings.json",
        Tool::ClaudeDesktop => "claude-desktop.claude_desktop_config.json",
    })
}

/// Puts `text` where `tool` reads its config, and returns that path.
fn install(home: &Home, tool: Tool, text: &str) -> PathBuf {
    let path = tool.config_path(home);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

fn claude_settings(home: &TempHome) -> PathBuf {
    home.dir.path().join(".claude").join("settings.json")
}

fn local(home: &TempHome) -> Target {
    Target::InAppHost {
        command: home.dir.path().join("bin").join("keefast-agent"),
        endpoint: None,
    }
}

fn remote() -> Target {
    Target::HeadlessHost {
        url: "https://keefast.example.net:7807".to_owned(),
        ca: None,
    }
}

/// The tool's config as it reads it, as JSON.
fn read(tool: Tool, path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap();
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    match tool {
        Tool::Codex => {
            let value: toml_value::Value = toml_value::from_str(text).unwrap();
            serde_json::to_value(value).unwrap()
        }
        _ => jsonc_parser::parse_to_serde_value::<Value>(text, &Default::default()).unwrap(),
    }
}

/// toml as serde reads it, through the `toml_edit` Connect uses.
mod toml_value {
    pub use serde_json::Value;

    pub fn from_str(text: &str) -> Result<Value, String> {
        let document: toml_edit::DocumentMut = text
            .parse()
            .map_err(|e: toml_edit::TomlError| e.to_string())?;
        Ok(item(document.as_item()))
    }

    fn item(item: &toml_edit::Item) -> Value {
        match item {
            toml_edit::Item::Value(value) => self::value(value),
            toml_edit::Item::Table(table) => Value::Object(
                table
                    .iter()
                    .map(|(key, value)| (key.to_owned(), self::item(value)))
                    .collect(),
            ),
            _ => Value::Null,
        }
    }

    fn value(value: &toml_edit::Value) -> Value {
        match value {
            toml_edit::Value::String(s) => Value::String(s.value().clone()),
            toml_edit::Value::Boolean(b) => Value::Bool(*b.value()),
            toml_edit::Value::Integer(i) => Value::from(*i.value()),
            toml_edit::Value::Array(a) => Value::Array(a.iter().map(self::value).collect()),
            toml_edit::Value::InlineTable(t) => Value::Object(
                t.iter()
                    .map(|(key, value)| (key.to_owned(), self::value(value)))
                    .collect(),
            ),
            _ => Value::Null,
        }
    }
}

fn servers_key(tool: Tool) -> &'static str {
    if tool == Tool::Codex {
        "mcp_servers"
    } else {
        "mcpServers"
    }
}

/// The `keefast` server a tool would read from its config.
fn keefast_server(tool: Tool, path: &Path) -> Option<Value> {
    read(tool, path)
        .get(servers_key(tool))
        .and_then(|servers| servers.get("keefast"))
        .cloned()
}

/// The server, as each tool's documentation writes it, that reaches the In-app host.
fn expected_local(tool: Tool, command: &Path, token: &str) -> Value {
    let command = command.display().to_string();
    let env = json!({ "KEEFAST_AGENT_TOKEN": token });
    match tool {
        Tool::ClaudeCode | Tool::Cursor => {
            json!({ "type": "stdio", "command": command, "args": ["mcp"], "env": env })
        }
        Tool::VsCode => {
            json!({ "type": "stdio", "command": command, "args": ["mcp"], "env": env, "tools": ["*"] })
        }
        Tool::Codex | Tool::GeminiCli | Tool::ClaudeDesktop => {
            json!({ "command": command, "args": ["mcp"], "env": env })
        }
    }
}

/// The server, as each tool's documentation writes it, that reaches a Headless host.
fn expected_remote(tool: Tool, token: &str) -> Value {
    let url = "https://keefast.example.net:7807/mcp";
    let headers = json!({ "Authorization": format!("Bearer {token}") });
    match tool {
        Tool::ClaudeCode => json!({ "type": "http", "url": url, "headers": headers }),
        Tool::VsCode => json!({ "type": "http", "url": url, "headers": headers, "tools": ["*"] }),
        Tool::Cursor => json!({ "url": url, "headers": headers }),
        Tool::GeminiCli => json!({ "httpUrl": url, "headers": headers }),
        Tool::Codex => json!({ "url": url, "http_headers": headers }),
        Tool::ClaudeDesktop => unreachable!("Claude Desktop has no Headless host"),
    }
}

/// `document` without the `keefast` server.
fn without_keefast(tool: Tool, mut document: Value) -> Value {
    if let Some(servers) = document
        .get_mut(servers_key(tool))
        .and_then(Value::as_object_mut)
    {
        servers.remove("keefast");
    }
    if let Some(set) = document
        .get_mut("shell_environment_policy")
        .and_then(Value::as_object_mut)
    {
        set.remove("set");
    }
    document
}

fn backups_of(home: &TempHome, tool: Tool) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(home.home.backups(tool)) else {
        return Vec::new();
    };
    let mut backups: Vec<PathBuf> = entries.map(|entry| entry.unwrap().path()).collect();
    backups.sort();
    backups
}

fn ours(token: &str) -> impl Fn(&str) -> bool + '_ {
    move |held| held == token
}

#[test]
fn each_tool_gets_keefast_through_the_in_app_host_beside_its_own_servers_and_settings() {
    for tool in Tool::ALL {
        let home = temp_home();
        let original = config_fixture(tool);
        let path = install(&home.home, tool, &original);
        let target = local(&home);
        let Target::InAppHost { command, .. } = &target else {
            unreachable!()
        };

        let connected = connect::connect(&home.home, tool, &target, TOKEN).unwrap();

        assert_eq!(connected.config, path, "{tool:?}");
        assert_eq!(
            keefast_server(tool, &path),
            Some(expected_local(tool, command, TOKEN)),
            "{tool:?}"
        );
        let before = tempfile::tempdir().unwrap();
        let unchanged = before.path().join(path.file_name().unwrap());
        fs::write(&unchanged, &original).unwrap();
        assert_eq!(
            without_keefast(tool, read(tool, &path)),
            without_keefast(tool, read(tool, &unchanged)),
            "{tool:?} keeps its other servers and settings"
        );
        let backups = backups_of(&home, tool);
        assert_eq!(backups.len(), 1, "{tool:?}");
        assert_eq!(
            fs::read_to_string(&backups[0]).unwrap(),
            original,
            "{tool:?}"
        );
        assert!(matches!(connected.replaced, Replaced::Nothing), "{tool:?}");
        let found = connect::found(&home.home, tool).unwrap().unwrap();
        assert_eq!(
            found.token.as_deref().map(String::as_str),
            Some(TOKEN),
            "{tool:?}"
        );
    }
}

#[test]
fn each_tool_that_can_reaches_a_headless_host_by_its_url_with_the_token_as_a_bearer_token() {
    for tool in Tool::ALL
        .into_iter()
        .filter(|tool| tool.reaches_headless_host())
    {
        let home = temp_home();
        let path = install(&home.home, tool, &config_fixture(tool));

        connect::connect(&home.home, tool, &remote(), TOKEN).unwrap();

        assert_eq!(
            keefast_server(tool, &path),
            Some(expected_remote(tool, TOKEN)),
            "{tool:?}"
        );
        let found = connect::found(&home.home, tool).unwrap().unwrap();
        assert_eq!(
            found.token.as_deref().map(String::as_str),
            Some(TOKEN),
            "{tool:?}"
        );
    }
}

#[test]
fn claude_desktop_is_refused_a_headless_host_and_its_config_is_left_alone() {
    let home = temp_home();
    let original = config_fixture(Tool::ClaudeDesktop);
    let path = install(&home.home, Tool::ClaudeDesktop, &original);

    let refused = connect::connect(&home.home, Tool::ClaudeDesktop, &remote(), TOKEN);

    assert!(
        matches!(refused, Err(ConnectError::NoHeadlessHost("Claude Desktop"))),
        "{refused:?}"
    );
    assert!(!Tool::ClaudeDesktop.reaches_headless_host());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(backups_of(&home, Tool::ClaudeDesktop).is_empty());
}

#[test]
fn disconnecting_leaves_each_config_byte_for_byte_as_it_was() {
    for tool in Tool::ALL {
        for target in [Some(remote()), None] {
            let home = temp_home();
            let target = target.unwrap_or_else(|| local(&home));
            if !tool.reaches_headless_host() && matches!(target, Target::HeadlessHost { .. }) {
                continue;
            }
            let original = config_fixture(tool);
            let path = install(&home.home, tool, &original);
            if tool == Tool::ClaudeCode {
                fs::create_dir_all(claude_settings(&home).parent().unwrap()).unwrap();
                fs::write(claude_settings(&home), fixture("claude-code.settings.json")).unwrap();
            }
            connect::connect(&home.home, tool, &target, TOKEN).unwrap();

            let disconnected = connect::disconnect(&home.home, tool, &ours(TOKEN));

            assert!(
                matches!(
                    disconnected.config,
                    Removal::Removed {
                        backup: Some(_),
                        ..
                    }
                ),
                "{tool:?}: {disconnected:?}"
            );
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                original,
                "{tool:?} {target:?}"
            );
            if tool == Tool::ClaudeCode {
                assert_eq!(
                    fs::read_to_string(claude_settings(&home)).unwrap(),
                    fixture("claude-code.settings.json")
                );
            }
            assert!(
                connect::found(&home.home, tool).unwrap().is_none(),
                "{tool:?}"
            );
        }
    }
}

#[test]
fn a_tool_with_no_config_yet_gets_one_with_only_keefast_in_it() {
    for tool in Tool::ALL {
        let home = temp_home();
        let path = tool.config_path(&home.home);
        assert!(!path.parent().unwrap().exists() || tool == Tool::ClaudeCode);
        let target = local(&home);

        let connected = connect::connect(&home.home, tool, &target, TOKEN).unwrap();

        let Target::InAppHost { command, .. } = &target else {
            unreachable!()
        };
        let mut expected = serde_json::Map::new();
        expected.insert(
            servers_key(tool).to_owned(),
            json!({ "keefast": expected_local(tool, command, TOKEN) }),
        );
        if tool == Tool::Codex {
            expected.insert(
                "shell_environment_policy".to_owned(),
                json!({ "set": { "KEEFAST_AGENT_TOKEN": TOKEN } }),
            );
        }
        assert_eq!(read(tool, &path), Value::Object(expected), "{tool:?}");
        assert!(connected.backups.iter().all(|backup| backup.exists()));
        assert!(
            backups_of(&home, tool).is_empty(),
            "{tool:?}: nothing was there to back up"
        );
    }
}

#[test]
fn an_empty_config_file_is_written_as_a_new_one() {
    for tool in Tool::ALL {
        let home = temp_home();
        let path = install(&home.home, tool, "  \n");

        connect::connect(&home.home, tool, &local(&home), TOKEN).unwrap();

        assert!(keefast_server(tool, &path).is_some(), "{tool:?}");
        assert_eq!(backups_of(&home, tool).len(), 1, "{tool:?}");
    }
}

#[test]
fn a_config_that_cant_be_read_is_left_untouched_and_nothing_is_backed_up() {
    let broken = [
        (Tool::ClaudeCode, "{\"mcpServers\": {"),
        // Claude Code reads its file as plain JSON: a comment makes it unreadable to it.
        (Tool::ClaudeCode, "{\n  // mine\n  \"theme\": \"dark\"\n}\n"),
        (Tool::Codex, "[mcp_servers.docs\ncommand = \"x\"\n"),
        (Tool::Cursor, "[\"not\", \"an\", \"object\"]"),
        (Tool::VsCode, "{\"mcpServers\": \"none\"}"),
        (Tool::GeminiCli, "{ \"mcpServers\": { 'single': 1 } }"),
        (Tool::ClaudeDesktop, "{\"mcpServers\": {},}"),
    ];
    for (tool, text) in broken {
        let home = temp_home();
        let path = install(&home.home, tool, text);

        let refused = connect::connect(&home.home, tool, &local(&home), TOKEN);

        assert!(
            matches!(refused, Err(ConnectError::Unparseable { .. })),
            "{tool:?} {text:?}: {refused:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), text, "{tool:?}");
        assert!(backups_of(&home, tool).is_empty(), "{tool:?}");
        // Disconnect leaves it too: it reads nothing of keefast's there, or nothing at all.
        let disconnected = connect::disconnect(&home.home, tool, &ours(TOKEN));
        assert!(
            matches!(
                disconnected.config,
                Removal::Failed(ConnectError::Unparseable { .. }) | Removal::NotThere { .. }
            ),
            "{tool:?} {text:?}: {disconnected:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), text, "{tool:?}");
    }
}

#[test]
fn connecting_again_replaces_the_keefast_server_where_it_stands_and_says_whose_token_it_held() {
    for tool in Tool::ALL {
        let home = temp_home();
        let path = install(&home.home, tool, &config_fixture(tool));
        connect::connect(&home.home, tool, &local(&home), OTHER_TOKEN).unwrap();
        let first = fs::read_to_string(&path).unwrap();

        let again = connect::connect(&home.home, tool, &local(&home), TOKEN).unwrap();

        assert!(
            matches!(&again.replaced, Replaced::Token(token) if token.as_str() == OTHER_TOKEN),
            "{tool:?}"
        );
        let second = fs::read_to_string(&path).unwrap();
        assert_eq!(
            second,
            first.replace(OTHER_TOKEN, TOKEN),
            "{tool:?}: only the token changed, in place"
        );
        assert_eq!(
            second.matches("keefast").count(),
            first.matches("keefast").count()
        );
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let of_config = backups_of(&home, tool)
            .iter()
            .filter(|backup| {
                backup
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(&format!("{name}."))
            })
            .count();
        assert_eq!(of_config, 2, "{tool:?}");
    }
}

#[test]
fn a_keefast_server_holding_another_token_isnt_taken_out() {
    for tool in Tool::ALL {
        let home = temp_home();
        let path = install(&home.home, tool, &config_fixture(tool));
        connect::connect(&home.home, tool, &local(&home), OTHER_TOKEN).unwrap();
        let connected = fs::read_to_string(&path).unwrap();

        let disconnected = connect::disconnect(&home.home, tool, &ours(TOKEN));

        assert!(
            matches!(disconnected.config, Removal::Elsewhere { .. }),
            "{tool:?}: {disconnected:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), connected, "{tool:?}");
    }
}

#[test]
fn disconnecting_a_tool_with_no_config_or_no_keefast_changes_nothing() {
    for tool in Tool::ALL {
        let home = temp_home();
        let gone = connect::disconnect(&home.home, tool, &ours(TOKEN));
        assert!(matches!(gone.config, Removal::NotThere { .. }), "{tool:?}");
        assert!(!tool.config_path(&home.home).exists());

        let original = config_fixture(tool);
        let path = install(&home.home, tool, &original);
        let untouched = connect::disconnect(&home.home, tool, &ours(TOKEN));
        assert!(
            matches!(untouched.config, Removal::NotThere { .. }),
            "{tool:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert!(backups_of(&home, tool).is_empty());
    }
}

#[test]
fn claude_codes_shell_gets_the_token_in_its_settings_env_and_a_headless_hosts_url_and_ca() {
    let home = temp_home();
    let settings = claude_settings(&home);
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, fixture("claude-code.settings.json")).unwrap();
    let ca = home.dir.path().join("keefast-ca.pem");

    let connected = connect::connect(
        &home.home,
        Tool::ClaudeCode,
        &Target::HeadlessHost {
            url: "https://keefast.example.net:7807/mcp/".to_owned(),
            ca: Some(ca.clone()),
        },
        TOKEN,
    )
    .unwrap();

    assert_eq!(
        connected.shell,
        Shell::Given {
            file: settings.clone()
        }
    );
    let env = read(Tool::ClaudeCode, &settings)["env"].clone();
    assert_eq!(
        env,
        json!({
            "DISABLE_AUTO_COMPACT": "1",
            "ANTHROPIC_BASE_URL": "https://proxy.example.com",
            "KEEFAST_AGENT_TOKEN": TOKEN,
            "KEEFAST_AGENT_URL": "https://keefast.example.net:7807/mcp",
            "KEEFAST_AGENT_CA": ca.display().to_string(),
        })
    );
    assert!(
        connected
            .notes
            .iter()
            .any(|note| note.contains("must trust the CA")),
        "{:?}",
        connected.notes
    );

    // Moved to the In-app host, its shell stops reaching the Headless host.
    connect::connect(&home.home, Tool::ClaudeCode, &local(&home), OTHER_TOKEN).unwrap();

    let env = read(Tool::ClaudeCode, &settings)["env"].clone();
    assert_eq!(
        env,
        json!({
            "DISABLE_AUTO_COMPACT": "1",
            "ANTHROPIC_BASE_URL": "https://proxy.example.com",
            "KEEFAST_AGENT_TOKEN": OTHER_TOKEN,
        })
    );
}

#[test]
fn codexs_shell_gets_the_token_through_its_shell_environment_policy() {
    let home = temp_home();
    let path = install(&home.home, Tool::Codex, &config_fixture(Tool::Codex));

    let connected = connect::connect(&home.home, Tool::Codex, &remote(), TOKEN).unwrap();

    assert_eq!(connected.shell, Shell::Given { file: path.clone() });
    assert_eq!(
        read(Tool::Codex, &path)["shell_environment_policy"],
        json!({
            "inherit": "all",
            "set": {
                "KEEFAST_AGENT_TOKEN": TOKEN,
                "KEEFAST_AGENT_URL": "https://keefast.example.net:7807/mcp",
            }
        })
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(
        text.contains("inherit = \"all\"   # keep the whole environment"),
        "comments are kept:\n{text}"
    );
}

#[test]
fn a_codex_policy_keeping_only_some_variables_is_pointed_out() {
    let home = temp_home();
    install(
        &home.home,
        Tool::Codex,
        "[shell_environment_policy]\ninclude_only = [\"PATH\", \"HOME\"]\n",
    );

    let connected = connect::connect(&home.home, Tool::Codex, &local(&home), TOKEN).unwrap();

    assert!(
        connected
            .notes
            .iter()
            .any(|note| note.contains("include_only")),
        "{:?}",
        connected.notes
    );
}

#[test]
fn tools_that_give_their_shell_no_variables_say_why() {
    for tool in [
        Tool::Cursor,
        Tool::VsCode,
        Tool::GeminiCli,
        Tool::ClaudeDesktop,
    ] {
        let home = temp_home();

        let connected = connect::connect(&home.home, tool, &local(&home), TOKEN).unwrap();

        let Shell::NotGiven { reason } = &connected.shell else {
            panic!("{tool:?} gave its shell the token: {:?}", connected.shell);
        };
        assert!(!reason.is_empty());
    }
}

#[test]
fn a_shell_settings_file_that_cant_be_read_doesnt_undo_the_server() {
    let home = temp_home();
    let settings = claude_settings(&home);
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(&settings, "{ not json").unwrap();

    let connected = connect::connect(&home.home, Tool::ClaudeCode, &local(&home), TOKEN).unwrap();

    assert!(
        matches!(&connected.shell, Shell::NotGiven { reason } if reason.contains("settings.json"))
    );
    assert_eq!(fs::read_to_string(&settings).unwrap(), "{ not json");
    assert!(keefast_server(Tool::ClaudeCode, &connected.config).is_some());
}

#[test]
fn an_in_app_host_on_another_endpoint_is_named_to_the_command() {
    let home = temp_home();
    let endpoint = home.dir.path().join("run").join("agent.sock");
    let Target::InAppHost { command, .. } = local(&home) else {
        unreachable!()
    };
    let target = Target::InAppHost {
        command,
        endpoint: Some(endpoint.clone()),
    };

    let connected = connect::connect(&home.home, Tool::Cursor, &target, TOKEN).unwrap();

    let server = keefast_server(Tool::Cursor, &connected.config).unwrap();
    assert_eq!(
        server["env"],
        json!({
            "KEEFAST_AGENT_TOKEN": TOKEN,
            "KEEFAST_AGENT_SOCKET": endpoint.display().to_string(),
        })
    );
}

#[test]
fn only_the_newest_backups_of_a_file_are_kept() {
    let home = temp_home();
    let path = install(&home.home, Tool::Cursor, &config_fixture(Tool::Cursor));

    for round in 0..KEPT_BACKUPS + 3 {
        connect::connect(
            &home.home,
            Tool::Cursor,
            &local(&home),
            &format!("kfa_{round}"),
        )
        .unwrap();
    }

    let backups = backups_of(&home, Tool::Cursor);
    assert_eq!(backups.len(), KEPT_BACKUPS);
    let newest = backups
        .iter()
        .map(|backup| fs::read_to_string(backup).unwrap())
        .filter(|text| text.contains(&format!("kfa_{}", KEPT_BACKUPS + 1)))
        .count();
    assert_eq!(
        newest, 1,
        "the last backup holds the config before the last Connect"
    );
    for backup in &backups {
        let name = backup.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("mcp.json."), "{name}");
        assert!(
            !name.ends_with(".json"),
            "{name}: no tool loads it as config"
        );
    }
    assert!(path.exists());
}

#[test]
fn each_tools_config_is_where_its_documentation_puts_it_on_this_os() {
    let home = temp_home();
    let at = |parts: &[&str]| {
        parts
            .iter()
            .fold(home.dir.path().to_path_buf(), |path, part| path.join(part))
    };
    let app_config: &[&str] = if cfg!(windows) {
        &["AppData", "Roaming"]
    } else if cfg!(target_os = "macos") {
        &["Library", "Application Support"]
    } else {
        &[".config"]
    };
    let data: &[&str] = if cfg!(windows) {
        &["AppData", "Roaming"]
    } else if cfg!(target_os = "macos") {
        &["Library", "Application Support"]
    } else {
        &[".local", "share"]
    };
    let expected = [
        (Tool::ClaudeCode, at(&[".claude.json"])),
        (Tool::Codex, at(&[".codex", "config.toml"])),
        (Tool::Cursor, at(&[".cursor", "mcp.json"])),
        (Tool::VsCode, at(&[".copilot", "mcp-config.json"])),
        (Tool::GeminiCli, at(&[".gemini", "settings.json"])),
        (
            Tool::ClaudeDesktop,
            at(&[app_config, &["Claude", "claude_desktop_config.json"]].concat()),
        ),
    ];
    for (tool, path) in expected {
        assert_eq!(tool.config_path(&home.home), path, "{tool:?}");
        assert_eq!(Tool::from_id(tool.id()), Some(tool));
    }
    assert_eq!(
        home.home.backups(Tool::Codex),
        at(&[data, &["keefast", "connect-backups", "codex"]].concat())
    );
}

#[test]
fn the_snippet_for_another_tool_holds_the_command_and_token_to_add_by_hand() {
    let command = PathBuf::from("/opt/keefast/keefast-agent");
    let target = Target::InAppHost {
        command: command.clone(),
        endpoint: None,
    };

    let snippet = connect::snippet(None, &target, TOKEN).unwrap();

    let value: Value = serde_json::from_str(&snippet).unwrap();
    assert_eq!(
        value,
        json!({ "mcpServers": { "keefast": {
            "command": command.display().to_string(),
            "args": ["mcp"],
            "env": { "KEEFAST_AGENT_TOKEN": TOKEN },
        }}})
    );
    let remote = connect::snippet(None, &remote(), TOKEN).unwrap();
    assert!(
        remote.contains("https://keefast.example.net:7807/mcp"),
        "{remote}"
    );
    assert!(remote.contains(&format!("Bearer {TOKEN}")), "{remote}");
    let codex = connect::snippet(Some(Tool::Codex), &target, TOKEN).unwrap();
    assert!(codex.starts_with("[mcp_servers.keefast]"), "{codex}");
}

#[test]
fn a_config_with_windows_line_endings_and_a_bom_keeps_both_through_connect_and_disconnect() {
    for (tool, name) in [
        (Tool::Codex, "codex.crlf.config.toml"),
        (Tool::VsCode, "vscode.crlf.mcp-config.json"),
    ] {
        for bom in ["", "\u{feff}"] {
            let home = temp_home();
            let original = format!("{bom}{}", fixture(name));
            assert!(original.contains("\r\n"), "{name} has CRLF line endings");
            let path = install(&home.home, tool, &original);

            connect::connect(&home.home, tool, &local(&home), TOKEN).unwrap();

            let connected = fs::read_to_string(&path).unwrap();
            assert!(connected.starts_with(bom), "{name} {bom:?}: {connected:?}");
            assert_eq!(connected.matches('\u{feff}').count(), bom.len().min(1));
            assert!(
                !connected.replace("\r\n", "").contains('\n'),
                "{name}: every line still ends in CRLF: {connected:?}"
            );
            assert!(keefast_server(tool, &path).is_some(), "{name}");

            let disconnected = connect::disconnect(&home.home, tool, &ours(TOKEN));

            assert!(
                matches!(disconnected.config, Removal::Removed { .. }),
                "{name}: {disconnected:?}"
            );
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                original,
                "{name} {bom:?}"
            );
        }
    }
}

#[test]
fn a_json_config_with_a_bom_is_read_as_its_tool_reads_it() {
    let home = temp_home();
    let original = format!("\u{feff}{}", config_fixture(Tool::Cursor));
    let path = install(&home.home, Tool::Cursor, &original);

    connect::connect(&home.home, Tool::Cursor, &local(&home), TOKEN).unwrap();

    let connected = fs::read_to_string(&path).unwrap();
    assert!(connected.starts_with('\u{feff}'));
    assert!(keefast_server(Tool::Cursor, &path).is_some());
}

#[test]
fn a_config_naming_keefast_or_its_servers_twice_is_never_written() {
    let twice = [
        r#"{"mcpServers": {"keefast": {"command": "a"}, "keefast": {"command": "b"}}}"#,
        r#"{"mcpServers": {"docs": {"command": "a"}}, "mcpServers": {"more": {"command": "b"}}}"#,
    ];
    for text in twice {
        let home = temp_home();
        let path = install(&home.home, Tool::Cursor, text);

        let refused = connect::connect(&home.home, Tool::Cursor, &local(&home), TOKEN);

        assert!(
            matches!(
                refused,
                Err(ConnectError::NotEditable { .. } | ConnectError::Unparseable { .. })
            ),
            "{text}: {refused:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(backups_of(&home, Tool::Cursor).is_empty(), "{text}");
    }
}

#[test]
fn checking_a_config_connect_couldnt_change_refuses_it_and_writes_nothing() {
    let text = r#"{"mcpServers": {"keefast": {"command": "a"}, "keefast": {"command": "b"}}}"#;
    for target in [local(&temp_home()), remote()] {
        let home = temp_home();
        let path = install(&home.home, Tool::Cursor, text);

        let refused = connect::check(&home.home, Tool::Cursor, &target);

        assert!(
            matches!(
                refused,
                Err(ConnectError::NotEditable { .. } | ConnectError::Unparseable { .. })
            ),
            "{refused:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(backups_of(&home, Tool::Cursor).is_empty());
    }
}

#[test]
fn checking_a_config_connect_can_change_writes_nothing() {
    let home = temp_home();
    let text = config_fixture(Tool::Codex);
    let path = install(&home.home, Tool::Codex, &text);

    let checked = connect::check(&home.home, Tool::Codex, &remote()).unwrap();

    assert!(checked.is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert!(backups_of(&home, Tool::Codex).is_empty());
}

#[cfg(unix)]
#[test]
fn checking_a_config_in_a_directory_connect_cant_write_refuses_it_and_leaves_nothing_there() {
    use std::os::unix::fs::PermissionsExt;
    let home = temp_home();
    let text = config_fixture(Tool::Cursor);
    let path = install(&home.home, Tool::Cursor, &text);
    let dir = path.parent().unwrap().to_owned();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();

    let refused = connect::check(&home.home, Tool::Cursor, &remote());

    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(refused, Err(ConnectError::Io { .. })),
        "{refused:?}"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    let left: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, [path.file_name().unwrap().to_owned()]);
}

#[test]
fn disconnect_never_says_it_took_out_a_keefast_server_still_there() {
    let server = format!(r#"{{"command": "a", "env": {{"KEEFAST_AGENT_TOKEN": "{TOKEN}"}}}}"#);
    let docs = r#"{"command": "echo"}"#;
    let texts = [
        format!(
            r#"{{"mcpServers": {{"keefast": {server}, "docs": {docs}, "keefast": {server}}}}}"#
        ),
        format!(r#"{{"mcpServers": {{"keefast": {server}, "keefast": {server}}}}}"#),
    ];
    for text in texts {
        let home = temp_home();
        let path = install(&home.home, Tool::Cursor, &text);

        let disconnected = connect::disconnect(&home.home, Tool::Cursor, &ours(TOKEN));

        let left = fs::read_to_string(&path).unwrap();
        match disconnected.config {
            // Taken out only if no server holding the token is left.
            Removal::Removed { .. } => assert!(!left.contains(TOKEN), "{left}"),
            other => {
                assert!(
                    matches!(other, Removal::Failed(ConnectError::NotEditable { .. })),
                    "{other:?}"
                );
                assert_eq!(left, text);
            }
        }
    }
}

#[test]
fn a_config_that_is_no_link_is_said_to_be_written_where_the_tool_reads_it() {
    for tool in Tool::ALL {
        for there in [false, true] {
            let home = temp_home();
            if there {
                install(&home.home, tool, &config_fixture(tool));
            }

            let connected = connect::connect(&home.home, tool, &local(&home), TOKEN).unwrap();

            assert_eq!(
                connected.written, connected.config,
                "{tool:?}, there: {there}"
            );
        }
    }
}

#[test]
fn a_command_that_isnt_there_is_never_written_into_a_config() {
    let home = temp_home();
    let target = Target::InAppHost {
        command: home.dir.path().join("nowhere").join("keefast-agent"),
        endpoint: None,
    };

    let refused = connect::connect(&home.home, Tool::Cursor, &target, TOKEN);

    assert!(
        matches!(refused, Err(ConnectError::NoCommand { .. })),
        "{refused:?}"
    );
    assert!(!Tool::Cursor.config_path(&home.home).exists());
}

#[test]
fn neither_what_connect_found_nor_what_it_did_prints_a_token() {
    let home = temp_home();
    connect::connect(&home.home, Tool::ClaudeCode, &local(&home), OTHER_TOKEN).unwrap();

    let connected = connect::connect(&home.home, Tool::ClaudeCode, &local(&home), TOKEN).unwrap();
    let found = connect::found(&home.home, Tool::ClaudeCode)
        .unwrap()
        .unwrap();

    for printed in [format!("{connected:?}"), format!("{found:?}")] {
        assert!(!printed.contains(TOKEN), "{printed}");
        assert!(!printed.contains(OTHER_TOKEN), "{printed}");
        assert!(!printed.contains("kfa_"), "{printed}");
    }
}

#[test]
fn connect_says_what_keefast_server_it_replaced() {
    let home = temp_home();
    let nothing = connect::connect(&home.home, Tool::Cursor, &local(&home), TOKEN).unwrap();
    assert!(matches!(nothing.replaced, Replaced::Nothing), "{nothing:?}");

    install(
        &home.home,
        Tool::Cursor,
        r#"{"mcpServers": {"keefast": {"command": "keefast-agent", "args": ["mcp"]}}}"#,
    );
    let by_hand = connect::connect(&home.home, Tool::Cursor, &local(&home), TOKEN).unwrap();
    assert!(
        matches!(by_hand.replaced, Replaced::WithoutToken),
        "{by_hand:?}"
    );

    let again = connect::connect(&home.home, Tool::Cursor, &local(&home), OTHER_TOKEN).unwrap();
    assert!(matches!(&again.replaced, Replaced::Token(token) if token.as_str() == TOKEN));
}

#[test]
fn a_comment_above_a_keefast_table_written_by_hand_outlives_disconnect() {
    let home = temp_home();
    let text = "# Servers I use.\n[mcp_servers.keefast]\ncommand = \"old\"\n\n[mcp_servers.docs]\ncommand = \"echo\"\n";
    let path = install(&home.home, Tool::Codex, text);
    connect::connect(&home.home, Tool::Codex, &local(&home), TOKEN).unwrap();

    let disconnected = connect::disconnect(&home.home, Tool::Codex, &ours(TOKEN));

    assert!(
        matches!(disconnected.config, Removal::Removed { .. }),
        "{disconnected:?}"
    );
    let left = fs::read_to_string(&path).unwrap();
    assert!(left.starts_with("# Servers I use.\n"), "{left}");
    assert!(
        left.contains("[mcp_servers.docs]\ncommand = \"echo\"\n"),
        "{left}"
    );
    assert!(!left.contains("keefast"), "{left}");
}

#[cfg(unix)]
mod unix {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_new_config_its_directory_and_every_backup_are_the_users_alone() {
        let home = temp_home();
        let connected = connect::connect(&home.home, Tool::Cursor, &local(&home), TOKEN).unwrap();
        assert_eq!(mode(&connected.config), 0o600);
        assert_eq!(mode(connected.config.parent().unwrap()), 0o700);

        connect::connect(&home.home, Tool::Cursor, &local(&home), OTHER_TOKEN).unwrap();

        let backups = backups_of(&home, Tool::Cursor);
        assert_eq!(backups.len(), 1);
        assert_eq!(mode(&backups[0]), 0o600);
        assert_eq!(mode(&home.home.backups(Tool::Cursor)), 0o700);
    }

    #[test]
    fn a_config_given_a_token_is_left_to_its_user_alone_even_read_only() {
        for (before, after) in [
            (0o644, 0o600),
            (0o640, 0o600),
            (0o444, 0o400),
            (0o600, 0o600),
        ] {
            let home = temp_home();
            let path = install(
                &home.home,
                Tool::GeminiCli,
                &config_fixture(Tool::GeminiCli),
            );
            fs::set_permissions(&path, fs::Permissions::from_mode(before)).unwrap();

            connect::connect(&home.home, Tool::GeminiCli, &local(&home), TOKEN).unwrap();

            assert_eq!(mode(&path), after, "{before:o}");
            assert!(keefast_server(Tool::GeminiCli, &path).is_some());
        }
    }

    #[test]
    fn the_settings_that_give_a_shell_its_token_are_left_to_its_user_alone() {
        let home = temp_home();
        let settings = claude_settings(&home);
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, fixture("claude-code.settings.json")).unwrap();
        fs::set_permissions(&settings, fs::Permissions::from_mode(0o644)).unwrap();

        connect::connect(&home.home, Tool::ClaudeCode, &local(&home), TOKEN).unwrap();

        assert_eq!(mode(&settings), 0o600);
    }

    #[test]
    fn disconnect_leaves_a_config_the_mode_it_finds() {
        for found in [0o644, 0o640, 0o444, 0o600] {
            let home = temp_home();
            let path = install(&home.home, Tool::Codex, &config_fixture(Tool::Codex));
            connect::connect(&home.home, Tool::Codex, &local(&home), TOKEN).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(found)).unwrap();

            connect::disconnect(&home.home, Tool::Codex, &ours(TOKEN));

            assert_eq!(mode(&path), found, "{found:o}");
            assert!(keefast_server(Tool::Codex, &path).is_none());
        }
    }

    #[test]
    fn a_config_linked_from_inside_the_home_directory_is_written_where_the_link_leads() {
        let home = temp_home();
        let dotfiles = home.dir.path().join("dotfiles");
        fs::create_dir_all(&dotfiles).unwrap();
        let real = dotfiles.join("cursor-mcp.json");
        fs::write(&real, config_fixture(Tool::Cursor)).unwrap();
        let path = Tool::Cursor.config_path(&home.home);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(&real, &path).unwrap();

        let connected = connect::connect(&home.home, Tool::Cursor, &local(&home), TOKEN).unwrap();

        assert_eq!(connected.config, path);
        assert_eq!(connected.written, fs::canonicalize(&real).unwrap());
        assert!(
            fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(keefast_server(Tool::Cursor, &real).is_some());
    }

    #[test]
    fn a_home_directory_reached_through_a_link_makes_no_link_of_its_config() {
        let home = temp_home();
        let elsewhere = tempfile::tempdir().unwrap();
        let linked = elsewhere.path().join("home");
        symlink(home.dir.path(), &linked).unwrap();
        let through = Home::at(&linked);
        install(&through, Tool::Cursor, &config_fixture(Tool::Cursor));

        let connected = connect::connect(&through, Tool::Cursor, &local(&home), TOKEN).unwrap();

        assert_eq!(connected.written, connected.config);
        assert!(keefast_server(Tool::Cursor, &connected.config).is_some());
    }

    #[test]
    fn a_config_linked_from_outside_the_home_directory_is_refused() {
        let home = temp_home();
        let elsewhere = tempfile::tempdir().unwrap();
        let real = elsewhere.path().join("mcp.json");
        let original = config_fixture(Tool::Cursor);
        fs::write(&real, &original).unwrap();
        let path = Tool::Cursor.config_path(&home.home);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(&real, &path).unwrap();
        // A linked directory leads outside as surely as a linked file.
        let codex_dir = home.dir.path().join(".codex");
        symlink(elsewhere.path(), &codex_dir).unwrap();

        let refused = connect::connect(&home.home, Tool::Cursor, &local(&home), TOKEN);
        let refused_dir = connect::connect(&home.home, Tool::Codex, &local(&home), TOKEN);

        assert!(
            matches!(refused, Err(ConnectError::OutsideHome { .. })),
            "{refused:?}"
        );
        assert!(
            matches!(refused_dir, Err(ConnectError::OutsideHome { .. })),
            "{refused_dir:?}"
        );
        assert_eq!(fs::read_to_string(&real).unwrap(), original);
        assert!(!elsewhere.path().join("config.toml").exists());
    }
}

const THIRD_TOKEN: &str = "kfa_third-token-5555555555";

#[test]
fn putting_back_what_a_connect_replaced_leaves_each_config_and_shell_as_they_were() {
    for tool in Tool::ALL {
        for first in [Some(remote()), None] {
            let home = temp_home();
            let first = first.unwrap_or_else(|| local(&home));
            let then = if tool.reaches_headless_host() {
                remote()
            } else {
                local(&home)
            };
            if !tool.reaches_headless_host() && matches!(first, Target::HeadlessHost { .. }) {
                continue;
            }
            let path = install(&home.home, tool, &config_fixture(tool));
            if tool == Tool::ClaudeCode {
                fs::create_dir_all(claude_settings(&home).parent().unwrap()).unwrap();
                fs::write(claude_settings(&home), fixture("claude-code.settings.json")).unwrap();
            }
            connect::connect(&home.home, tool, &first, OTHER_TOKEN).unwrap();
            let config_before = fs::read_to_string(&path).unwrap();
            let settings_before = fs::read_to_string(claude_settings(&home)).ok();

            let connected = connect::connect(&home.home, tool, &then, TOKEN).unwrap();
            let put = connect::put_back(&home.home, tool, &connected, TOKEN);

            assert!(
                matches!(
                    put.config,
                    Removal::Removed {
                        backup: Some(_),
                        ..
                    }
                ),
                "{tool:?}: {put:?}"
            );
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                config_before,
                "{tool:?} {first:?}"
            );
            assert_eq!(
                fs::read_to_string(claude_settings(&home)).ok(),
                settings_before,
                "{tool:?} {first:?}"
            );
            let found = connect::found(&home.home, tool).unwrap().unwrap();
            assert_eq!(
                found.token.as_deref().map(String::as_str),
                Some(OTHER_TOKEN)
            );
        }
    }
}

#[test]
fn putting_back_a_server_written_by_hand_keeps_it_whole_and_what_changed_since() {
    let home = temp_home();
    let by_hand = r#"{
  // written by hand
  "mcpServers": {
    "keefast": {
      "url": "https://old.example.net/mcp",
      "headers": { "Authorization": "Bearer kfa_second-token-9876543210" },
      "timeout": 30,
      "ratio": 1.5e3,
      "disabled": false,
      "note": null,
      "tags": ["a", 2, true]
    }
  }
}
"#;
    let path = install(&home.home, Tool::Cursor, by_hand);
    let held = keefast_server(Tool::Cursor, &path).unwrap();
    let connected = connect::connect(&home.home, Tool::Cursor, &remote(), TOKEN).unwrap();
    // Another server is added meanwhile, as the tool or the user may.
    let text = fs::read_to_string(&path).unwrap().replacen(
        "\"mcpServers\": {",
        "\"mcpServers\": {\n    \"added\": { \"command\": \"added-meanwhile\" },",
        1,
    );
    fs::write(&path, text).unwrap();

    let put = connect::put_back(&home.home, Tool::Cursor, &connected, TOKEN);

    assert!(matches!(put.config, Removal::Removed { .. }), "{put:?}");
    assert_eq!(keefast_server(Tool::Cursor, &path), Some(held));
    let document = read(Tool::Cursor, &path);
    assert_eq!(
        document["mcpServers"]["added"]["command"],
        "added-meanwhile"
    );
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("// written by hand"), "{text}");
    let order: Vec<_> = [
        "\"url\"",
        "\"headers\"",
        "\"timeout\"",
        "\"disabled\"",
        "\"note\"",
    ]
    .iter()
    .map(|key| text.find(key).unwrap())
    .collect();
    assert!(order.is_sorted(), "its keys keep their order:\n{text}");
}

#[test]
fn putting_back_leaves_a_keefast_server_that_holds_another_token_since() {
    for tool in Tool::ALL {
        let home = temp_home();
        let path = install(&home.home, tool, &config_fixture(tool));
        connect::connect(&home.home, tool, &local(&home), OTHER_TOKEN).unwrap();
        let connected = connect::connect(&home.home, tool, &local(&home), TOKEN).unwrap();
        connect::connect(&home.home, tool, &local(&home), THIRD_TOKEN).unwrap();
        let since = fs::read_to_string(&path).unwrap();

        let put = connect::put_back(&home.home, tool, &connected, TOKEN);

        assert!(
            matches!(put.config, Removal::Elsewhere { .. }),
            "{tool:?}: {put:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), since, "{tool:?}");
    }
}

#[test]
fn putting_back_a_connect_that_replaced_nothing_takes_keefast_out() {
    for tool in Tool::ALL {
        let home = temp_home();
        let original = config_fixture(tool);
        let path = install(&home.home, tool, &original);
        let connected = connect::connect(&home.home, tool, &local(&home), TOKEN).unwrap();

        let put = connect::put_back(&home.home, tool, &connected, TOKEN);

        assert!(matches!(put.config, Removal::Removed { .. }), "{tool:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), original, "{tool:?}");
    }
}
