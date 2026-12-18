//! Connect (ADR 0016 "Narrow by default"; spec #213 stories 51 to 59): writing keefast into an
//! AI tool's MCP config, so that the tool reaches keefast without anyone copying a token or
//! editing a file, and taking it out again.
//!
//! For each supported [`Tool`] this module knows where its user-level config lives under a
//! given home directory ([`Home`]), the server entry it reads, and where it lets a config give
//! the shell commands its agent runs an environment variable. [`connect`] adds or replaces a
//! server called `keefast`, [`disconnect`] removes it, and [`found`] reads which token it
//! holds, which is how a connection is recognised later: keefast keeps no list of its own.
//! [`snippet`] is the same entry as text, to add by hand to a tool whose config keefast doesn't
//! write.
//!
//! A server reaches one of two hosts ([`Target`]):
//! - the **In-app host**, through `keefast-agent mcp`, run by the tool with the token in
//!   `KEEFAST_AGENT_TOKEN`; its shell gets the token, without `KEEFAST_AGENT_URL`;
//! - a **Headless host**, at its `https://…/mcp` with the token as a bearer token; its shell
//!   gets the token, `KEEFAST_AGENT_URL`, and `KEEFAST_AGENT_CA` when the host has its own CA.
//!
//! Everything else in the file is kept as it was, byte for byte: other servers, other settings,
//! their order and their comments (`json` and `codex`). A file that can't be read as the tool
//! reads it is left alone, and so is one that leads out of the home directory through a link;
//! each change is backed up first, written atomically, readable by the user only, and read back
//! to check it holds what was meant (`files`).
//!
//! Nothing here starts a tool or runs its own `mcp add` command: the files are the interface,
//! and a test can point [`Home`] at a temporary directory.

mod codex;
mod files;
mod json;

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;
use zeroize::Zeroizing;

pub use files::KEPT_BACKUPS;
use json::{Dialect, Edit, Json};

/// The name Connect gives keefast's server in every tool's config.
pub const SERVER_NAME: &str = "keefast";
/// The variables `keefast-agent mcp`, `run` and `store` read.
pub const TOKEN_VARIABLE: &str = "KEEFAST_AGENT_TOKEN";
pub const URL_VARIABLE: &str = "KEEFAST_AGENT_URL";
pub const CA_VARIABLE: &str = "KEEFAST_AGENT_CA";
/// Names the In-app host's socket or pipe when it isn't the user's usual one
/// ([`crate::local::ENDPOINT_ENV`]).
const ENDPOINT_VARIABLE: &str = crate::local::ENDPOINT_ENV;

/// An AI tool Connect writes the config of.
///
/// Each tool's config was read from its own documentation on 2026-12-16; the source is beside
/// each in [`Tool::place`] and [`server`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Tool {
    ClaudeCode,
    Codex,
    Cursor,
    VsCode,
    GeminiCli,
    ClaudeDesktop,
}

/// Whether, and where, a tool lets its config give its agent's shell commands a variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellSupport {
    /// It does: Connect gives the shell the token there.
    Given,
    /// It doesn't, for the reason given.
    NotGiven(&'static str),
}

impl Tool {
    /// Every tool Connect supports, in the order the app lists them.
    pub const ALL: [Tool; 6] = [
        Tool::ClaudeCode,
        Tool::Codex,
        Tool::Cursor,
        Tool::VsCode,
        Tool::GeminiCli,
        Tool::ClaudeDesktop,
    ];

    /// A short, stable name for the tool, as the app and `keefast-agent connect` name it.
    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Cursor => "cursor",
            Self::VsCode => "vscode",
            Self::GeminiCli => "gemini-cli",
            Self::ClaudeDesktop => "claude-desktop",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.id() == id)
    }

    /// The tool's name, as people call it.
    pub fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Cursor => "Cursor",
            Self::VsCode => "VS Code",
            Self::GeminiCli => "Gemini CLI",
            Self::ClaudeDesktop => "Claude Desktop",
        }
    }

    /// The file holding the tool's user-level MCP servers.
    pub fn config_path(self, home: &Home) -> PathBuf {
        self.place(home).path
    }

    /// Whether the tool's config can reach a Headless host: an HTTP server with a header.
    pub fn reaches_headless_host(self) -> bool {
        // Claude Desktop reaches remote servers only as connectors added in its settings, which
        // take a URL and OAuth, not a header (modelcontextprotocol.io, "Connect to remote MCP
        // servers", read 2026-12-16); its config file holds local servers only.
        self != Self::ClaudeDesktop
    }

    /// Whether the tool gives its agent's shell the token, and why not.
    pub fn shell(self) -> ShellSupport {
        match self {
            // `env` in ~/.claude/settings.json: "Sets environment variables for every session
            // and subprocesses Claude Code starts" (code.claude.com/docs/en/settings-reference,
            // read 2026-12-16).
            Self::ClaudeCode => ShellSupport::Given,
            // `[shell_environment_policy] set`, applied after its excludes and before
            // `include_only` (github.com/openai/codex, codex-rs/protocol/src/config_types.rs,
            // read 2026-12-16).
            Self::Codex => ShellSupport::Given,
            Self::Cursor => ShellSupport::NotGiven(
                "Cursor has no setting that gives its agent's terminal a variable: its agent \
                 inherits Cursor's own environment.",
            ),
            Self::VsCode => ShellSupport::NotGiven(
                "VS Code's MCP config can't give its agent's terminal a variable, and its \
                 terminal settings would give the token to every terminal you open.",
            ),
            Self::GeminiCli => ShellSupport::NotGiven(
                "Gemini CLI has no setting of its own for its shell's variables, and with its \
                 environment redaction or strict sanitisation on it removes variables named \
                 like *TOKEN* from the shell commands it runs.",
            ),
            Self::ClaudeDesktop => ShellSupport::NotGiven(
                "Claude Desktop doesn't run shell commands on this computer.",
            ),
        }
    }

    /// Where the tool's config is and how it is written.
    fn place(self, home: &Home) -> Place {
        match self {
            // Claude Code: user-scope servers are "~/.claude.json, under the top-level
            // mcpServers key"; with CLAUDE_CONFIG_DIR set, ".claude.json from inside that
            // directory instead"; on Windows %USERPROFILE%\.claude.json
            // (code.claude.com/docs/en/mcp-quickstart and /en/mcp, read 2026-12-16). Claude Code
            // writes this file itself, as plain JSON.
            Self::ClaudeCode => {
                let base = home.claude.clone();
                Place {
                    path: base.as_deref().unwrap_or(&home.home).join(".claude.json"),
                    boundary: base.unwrap_or_else(|| home.home.clone()),
                    format: Format::Json(Dialect::Strict),
                }
            }
            // Codex: $CODEX_HOME/config.toml, ~/.codex/config.toml by default, with
            // [mcp_servers.<name>] tables (github.com/openai/codex, codex-rs/config, read
            // 2026-12-16).
            Self::Codex => {
                let base = home
                    .codex
                    .clone()
                    .unwrap_or_else(|| home.home.join(".codex"));
                Place {
                    path: base.join("config.toml"),
                    boundary: home.codex.clone().unwrap_or_else(|| home.home.clone()),
                    format: Format::Toml,
                }
            }
            // Cursor: "~/.cursor/mcp.json in your home directory for tools in every project"
            // (cursor.com/docs/mcp, read 2026-12-16). Cursor is VS Code's editor, whose JSON
            // files take comments.
            Self::Cursor => Place {
                path: home.home.join(".cursor").join("mcp.json"),
                boundary: home.home.clone(),
                format: Format::Json(Dialect::Commented),
            },
            // VS Code: since 1.140, user servers go in the portable Copilot file,
            // $COPILOT_HOME/mcp-config.json or ~/.copilot/mcp-config.json, under mcpServers;
            // the profile's mcp.json and its `servers` format are deprecated
            // (github.com/microsoft/vscode-docs, docs/agents/reference/mcp-configuration.md and
            // release-notes/v1_140.md, read 2026-12-16). GitHub Copilot CLI reads the same file.
            Self::VsCode => {
                let base = home
                    .copilot
                    .clone()
                    .unwrap_or_else(|| home.home.join(".copilot"));
                Place {
                    path: base.join("mcp-config.json"),
                    boundary: home.copilot.clone().unwrap_or_else(|| home.home.clone()),
                    format: Format::Json(Dialect::Commented),
                }
            }
            // Gemini CLI: ~/.gemini/settings.json, the home being $GEMINI_CLI_HOME when set
            // (github.com/google-gemini/gemini-cli, docs/reference/configuration.md and
            // packages/core/src/utils/paths.ts, read 2026-12-16).
            Self::GeminiCli => {
                let base = home.gemini.clone().unwrap_or_else(|| home.home.clone());
                Place {
                    path: base.join(".gemini").join("settings.json"),
                    boundary: base,
                    format: Format::Json(Dialect::Commented),
                }
            }
            // Claude Desktop: claude_desktop_config.json in ~/Library/Application Support/Claude
            // on macOS, %APPDATA%\Claude on Windows and ~/.config/Claude on Linux
            // (modelcontextprotocol.io, "Build an MCP server", read 2026-12-16).
            Self::ClaudeDesktop => Place {
                path: home
                    .config
                    .join("Claude")
                    .join("claude_desktop_config.json"),
                boundary: home.home.clone(),
                format: Format::Json(Dialect::Strict),
            },
        }
    }

    /// Where the tool's shell gets its variables, when that is a file of its own.
    fn shell_place(self, home: &Home) -> Option<Place> {
        match self {
            Self::ClaudeCode => {
                let base = home.claude.clone();
                Some(Place {
                    path: base
                        .clone()
                        .unwrap_or_else(|| home.home.join(".claude"))
                        .join("settings.json"),
                    boundary: base.unwrap_or_else(|| home.home.clone()),
                    // Claude Code's settings files are plain JSON.
                    format: Format::Json(Dialect::Strict),
                })
            }
            _ => None,
        }
    }
}

/// A config file, the directory it must stay in, and its format.
struct Place {
    path: PathBuf,
    boundary: PathBuf,
    format: Format,
}

#[derive(Clone, Copy)]
enum Format {
    /// JSON with servers under `mcpServers`.
    Json(Dialect),
    /// Codex's TOML, with servers under `mcp_servers`.
    Toml,
}

/// A user's home directory, and the places tools keep their configs that depend on the OS.
#[derive(Debug, Clone)]
pub struct Home {
    home: PathBuf,
    /// The OS's per-user config directory: `~/.config` on Linux, `~/Library/Application
    /// Support` on macOS, `%APPDATA%` on Windows.
    config: PathBuf,
    /// The OS's per-user data directory, where keefast keeps the backups Connect makes.
    data: PathBuf,
    /// The directories some tools take from a variable, when it is set.
    claude: Option<PathBuf>,
    codex: Option<PathBuf>,
    copilot: Option<PathBuf>,
    gemini: Option<PathBuf>,
}

impl Home {
    /// The home directory `home`, with the OS's directories where they are by default, and no
    /// tool's directory moved by a variable: what tests use.
    pub fn at(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let (config, data) = if cfg!(windows) {
            let roaming = home.join("AppData").join("Roaming");
            (roaming.clone(), roaming)
        } else if cfg!(target_os = "macos") {
            let support = home.join("Library").join("Application Support");
            (support.clone(), support)
        } else {
            (home.join(".config"), home.join(".local").join("share"))
        };
        Self {
            home,
            config,
            data,
            claude: None,
            codex: None,
            copilot: None,
            gemini: None,
        }
    }

    /// The user's own home directory and OS directories, with `CLAUDE_CONFIG_DIR`,
    /// `CODEX_HOME`, `COPILOT_HOME` and `GEMINI_CLI_HOME` where they are set to absolute paths.
    pub fn for_current_user() -> Option<Self> {
        let home = dirs::home_dir()?;
        let variable = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        Some(Self {
            config: dirs::config_dir().unwrap_or_else(|| Self::at(&home).config),
            data: dirs::data_dir().unwrap_or_else(|| Self::at(&home).data),
            claude: variable("CLAUDE_CONFIG_DIR"),
            codex: variable("CODEX_HOME"),
            copilot: variable("COPILOT_HOME"),
            gemini: variable("GEMINI_CLI_HOME"),
            home,
        })
    }

    pub fn path(&self) -> &Path {
        &self.home
    }

    /// Where the backups of `tool`'s files go: `keefast/connect-backups/<tool>` in the data
    /// directory.
    pub fn backups(&self, tool: Tool) -> PathBuf {
        self.data
            .join("keefast")
            .join("connect-backups")
            .join(tool.id())
    }

    fn backups_of(&self, tool: Tool) -> files::Backups {
        files::Backups {
            dir: self.backups(tool),
        }
    }
}

/// The host a tool's server reaches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// The desktop app on this machine, through `keefast-agent mcp` at `command`. `endpoint`
    /// names the app's socket or pipe when it isn't the user's usual one.
    InAppHost {
        command: PathBuf,
        endpoint: Option<PathBuf>,
    },
    /// A Headless host at `url`, its own address or its `/mcp` endpoint's. `ca` is the PEM
    /// file of the CA its certificate is signed by, when it has its own.
    HeadlessHost { url: String, ca: Option<PathBuf> },
}

impl Target {
    /// The Headless host's MCP endpoint.
    fn mcp_url(url: &str) -> String {
        let base = url.trim_end_matches('/');
        let base = base.strip_suffix("/mcp").unwrap_or(base);
        format!("{base}/mcp")
    }

    /// What the tool's shell gets, or loses: the token, and the URL and CA only for a
    /// Headless host, so that a tool moved to the In-app host stops reaching the old one.
    fn shell_variables(&self, token: &str) -> Vec<(&'static str, Option<String>)> {
        let (url, ca) = match self {
            Self::InAppHost { .. } => (None, None),
            Self::HeadlessHost { url, ca } => (
                Some(Self::mcp_url(url)),
                ca.as_deref().map(|ca| ca.display().to_string()),
            ),
        };
        vec![
            (TOKEN_VARIABLE, Some(token.to_owned())),
            (URL_VARIABLE, url),
            (CA_VARIABLE, ca),
        ]
    }
}

/// Why Connect couldn't change a tool's config. Nothing was written when one is returned,
/// unless it says otherwise.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("{} can't be read as its tool reads it ({reason}), so keefast left it as it is", path.display())]
    Unparseable { path: PathBuf, reason: String },
    #[error("{} leads outside your home directory through a link, so keefast doesn't write it", path.display())]
    OutsideHome { path: PathBuf },
    #[error("{0} can't reach a Headless host from its config")]
    NoHeadlessHost(&'static str),
    #[error("{} changed while keefast was writing it, so keefast left it as it is: try again", path.display())]
    ChangedMeanwhile { path: PathBuf },
    #[error(
        "keefast can't change {} so that its tool reads the change, as when it names \"keefast\" \
         or its servers twice, so keefast left it as it is",
        path.display()
    )]
    NotEditable { path: PathBuf },
    #[error("keefast-agent isn't at {}, so keefast doesn't name it in a config", path.display())]
    NoCommand { path: PathBuf },
    #[error("keefast couldn't write {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
}

/// What [`connect`] did. Its `Debug` never shows a token.
pub struct Connected {
    /// The tool's config, which now has the `keefast` server.
    pub config: PathBuf,
    /// Where it was written: `config` itself, unless the config, or a directory on the way to it,
    /// is a link, when it is where the link leads, as a person would type it.
    pub written: PathBuf,
    /// The backups of the files it changed that were there before.
    pub backups: Vec<PathBuf>,
    /// The `keefast` server it replaced, if there was one.
    pub replaced: Replaced,
    /// Whether the tool's shell got the token.
    pub shell: Shell,
    /// What the user should know about this connection.
    pub notes: Vec<String>,
    /// What the config and its shell's file held for keefast before, for [`put_back`].
    before: Before,
}

/// What a tool's config, and its shell's file, held for keefast before a [`connect`]: the
/// `keefast` server as it was written, or none, and the shell's variables Connect sets. It is
/// what [`put_back`] puts back. Its `Debug` never shows a token.
#[derive(Default)]
struct Before {
    server: Option<Kept>,
    shell: Vec<(&'static str, Option<Json>)>,
}

/// A `keefast` server as a config had it written.
enum Kept {
    Json(Json),
    Toml(toml_edit::Item),
}

/// The variables Connect sets in a tool's shell.
const SHELL_VARIABLES: [&str; 3] = [TOKEN_VARIABLE, URL_VARIABLE, CA_VARIABLE];

impl Before {
    /// What `text`, the config at `place`, holds for keefast, and `tool`'s shell's own file.
    fn of(
        home: &Home,
        tool: Tool,
        place: &Place,
        text: Option<&str>,
    ) -> Result<Self, ConnectError> {
        let mut before = Self::default();
        match place.format {
            Format::Json(dialect) => {
                before.server = json::kept(text, dialect, SERVERS, SERVER_NAME)
                    .map_err(unparseable(&place.path))?
                    .map(Kept::Json);
            }
            Format::Toml => {
                let document = codex::parse(text).map_err(unparseable(&place.path))?;
                before.server = codex::server_item(&document, SERVER_NAME).map(Kept::Toml);
                for name in SHELL_VARIABLES {
                    let value = codex::shell_variable(&document, name).ok().flatten();
                    before.shell.push((name, value.map(Json::Str)));
                }
            }
        }
        // A shell's file that can't be read isn't changed either: nothing to put back.
        if let Some(shell_place) = tool.shell_place(home)
            && let Format::Json(dialect) = shell_place.format
            && let Ok(file) = files::open(&shell_place.path, &shell_place.boundary)
        {
            for name in SHELL_VARIABLES {
                let value = json::kept(file.text.as_deref(), dialect, ENV, name)
                    .ok()
                    .flatten();
                before.shell.push((name, value));
            }
        }
        Ok(before)
    }

    /// What the shell had for `name`: nothing when it isn't known.
    fn shell(&self, name: &str) -> Option<Json> {
        self.shell
            .iter()
            .find(|(held, _)| *held == name)
            .and_then(|(_, value)| value.clone())
    }
}

impl std::fmt::Debug for Connected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Connected")
            .field("config", &self.config)
            .field("written", &self.written)
            .field("backups", &self.backups)
            .field("replaced", &self.replaced)
            .field("shell", &self.shell)
            .field("notes", &self.notes)
            .finish()
    }
}

/// The `keefast` server a Connect replaced. Its `Debug` never shows the token.
pub enum Replaced {
    /// There was none.
    Nothing,
    /// One with no token where Connect puts it, as one written by hand may be.
    WithoutToken,
    /// One holding this token.
    Token(Zeroizing<String>),
}

impl std::fmt::Debug for Replaced {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Nothing => "Nothing",
            Self::WithoutToken => "WithoutToken",
            Self::Token(_) => "Token(..)",
        })
    }
}

/// Whether a tool's shell got the token, and where, or why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shell {
    Given { file: PathBuf },
    NotGiven { reason: String },
}

/// What a tool's config holds for keefast. Its `Debug` never shows the token.
pub struct Found {
    pub config: PathBuf,
    /// The token its `keefast` server has, if it has one where Connect puts it.
    pub token: Option<Zeroizing<String>>,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Found")
            .field("config", &self.config)
            .field("token", &self.token.as_ref().map(|_| ".."))
            .finish()
    }
}

/// What [`disconnect`] did with one of a tool's files.
#[derive(Debug)]
pub enum Removal {
    /// keefast was taken out; what the file held is in `backup`.
    Removed {
        file: PathBuf,
        backup: Option<PathBuf>,
    },
    /// There was nothing of keefast's to take out: no file, or nothing in it.
    NotThere { file: PathBuf },
    /// It holds keefast for another pairing, or one edited by hand, which was left.
    Elsewhere { file: PathBuf },
    /// It couldn't be changed.
    Failed(ConnectError),
}

/// What [`disconnect`] did: with the server, and with the shell's variables where they are in a
/// file of their own or the same one.
#[derive(Debug)]
pub struct Disconnected {
    pub config: Removal,
    pub shell: Option<Removal>,
}

/// The `keefast` server for `tool`, reaching `target` with `token`. Each shape is the one the
/// tool's documentation gives (read 2026-12-16):
/// - Claude Code: `{"type":"stdio","command","args","env"}`, `{"type":"http","url","headers"}`
///   (code.claude.com/docs/en/mcp, `claude mcp add-json`).
/// - Codex: `command`, `args`, `env`; `url` and `http_headers` (github.com/openai/codex,
///   codex-rs/config/src/mcp_types.rs).
/// - Cursor: `{"type":"stdio","command","args","env"}`, `{"url","headers"}`
///   (cursor.com/docs/mcp).
/// - VS Code: the portable format, `{"type":"stdio","command","args","env","tools":["*"]}` and
///   `{"type":"http","url","headers","tools":["*"]}` (github.com/microsoft/vscode-docs,
///   docs/agents/reference/mcp-configuration.md).
/// - Gemini CLI: `{"command","args","env"}`, `{"httpUrl","headers"}`
///   (github.com/google-gemini/gemini-cli, docs/tools/mcp-server.md).
/// - Claude Desktop: `{"command","args","env"}` (modelcontextprotocol.io, "Build an MCP
///   server").
fn server(tool: Option<Tool>, target: &Target, token: &str) -> Result<Json, ConnectError> {
    match target {
        Target::InAppHost { command, endpoint } => {
            let mut env = vec![(TOKEN_VARIABLE.to_owned(), Json::str(token))];
            if let Some(endpoint) = endpoint {
                env.push((
                    ENDPOINT_VARIABLE.to_owned(),
                    Json::str(endpoint.display().to_string()),
                ));
            }
            let command = Json::str(command.display().to_string());
            let args = Json::List(vec![Json::str("mcp")]);
            let env = Json::Obj(env);
            Ok(match tool {
                Some(Tool::ClaudeCode | Tool::Cursor) => Json::obj([
                    ("type", Json::str("stdio")),
                    ("command", command),
                    ("args", args),
                    ("env", env),
                ]),
                Some(Tool::VsCode) => Json::obj([
                    ("type", Json::str("stdio")),
                    ("command", command),
                    ("args", args),
                    ("env", env),
                    ("tools", Json::List(vec![Json::str("*")])),
                ]),
                Some(Tool::Codex | Tool::GeminiCli | Tool::ClaudeDesktop) | None => {
                    Json::obj([("command", command), ("args", args), ("env", env)])
                }
            })
        }
        Target::HeadlessHost { url, .. } => {
            let url = Json::str(Target::mcp_url(url));
            let headers = Json::obj([("Authorization", Json::str(format!("Bearer {token}")))]);
            match tool {
                Some(Tool::ClaudeDesktop) => {
                    Err(ConnectError::NoHeadlessHost(Tool::ClaudeDesktop.name()))
                }
                Some(Tool::ClaudeCode) | None => Ok(Json::obj([
                    ("type", Json::str("http")),
                    ("url", url),
                    ("headers", headers),
                ])),
                Some(Tool::VsCode) => Ok(Json::obj([
                    ("type", Json::str("http")),
                    ("url", url),
                    ("headers", headers),
                    ("tools", Json::List(vec![Json::str("*")])),
                ])),
                Some(Tool::Cursor) => Ok(Json::obj([("url", url), ("headers", headers)])),
                Some(Tool::GeminiCli) => Ok(Json::obj([("httpUrl", url), ("headers", headers)])),
                Some(Tool::Codex) => Ok(Json::obj([("url", url), ("http_headers", headers)])),
            }
        }
    }
}

/// The token a `keefast` server holds where Connect puts it: in its `env`, or as the bearer
/// token of its `headers` (`http_headers` for Codex).
fn token_in(server: &Value) -> Option<Zeroizing<String>> {
    let from_env = server
        .get("env")
        .and_then(|env| env.get(TOKEN_VARIABLE))
        .and_then(Value::as_str);
    let from_header = || {
        ["headers", "http_headers"]
            .iter()
            .filter_map(|key| server.get(key)?.get("Authorization")?.as_str())
            .find_map(|header| header.strip_prefix("Bearer "))
    };
    from_env
        .or_else(from_header)
        .map(|token| Zeroizing::new(token.trim().to_owned()))
}

fn unparseable(path: &Path) -> impl Fn(String) -> ConnectError + '_ {
    move |reason| ConnectError::Unparseable {
        path: path.to_owned(),
        reason,
    }
}

const SERVERS: &[&str] = &["mcpServers"];
const ENV: &[&str] = &["env"];

/// The `keefast` server in a config's text, as the tool reads it.
fn server_in(
    text: Option<&str>,
    format: Format,
    path: &Path,
) -> Result<Option<Value>, ConnectError> {
    match format {
        Format::Json(dialect) => {
            let document = json::read(text, dialect).map_err(unparseable(path))?;
            Ok(json::get(&document, SERVERS, SERVER_NAME).cloned())
        }
        Format::Toml => {
            let document = codex::parse(text).map_err(unparseable(path))?;
            codex::server(&document, SERVER_NAME).map_err(unparseable(path))
        }
    }
}

/// What the `keefast` server in `tool`'s config holds, if there is one.
pub fn found(home: &Home, tool: Tool) -> Result<Option<Found>, ConnectError> {
    let place = tool.place(home);
    let file = files::open(&place.path, &place.boundary)?;
    let server = server_in(file.text.as_deref(), place.format, &place.path)?;
    Ok(server.map(|server| Found {
        config: place.path.clone(),
        token: token_in(&server),
    }))
}

/// Checks that `tool`'s config can be changed: that it leads nowhere outside its directory,
/// reads as the tool reads it, and would hold a `keefast` server reaching `target` once
/// [`connect`] changed it, as when it names no key twice. Nothing is written. What it holds for
/// keefast, if anything, is returned.
pub fn check(home: &Home, tool: Tool, target: &Target) -> Result<Option<Found>, ConnectError> {
    if matches!(target, Target::HeadlessHost { .. }) && !tool.reaches_headless_host() {
        return Err(ConnectError::NoHeadlessHost(tool.name()));
    }
    let found = found(home, tool)?;
    let place = tool.place(home);
    let file = files::open(&place.path, &place.boundary)?;
    // A token of the shape a real one has, which is never written.
    edited(
        tool,
        &place,
        file.text.as_deref(),
        target,
        "kfa_checking-the-config-only",
    )?;
    files::writable(&file)?;
    Ok(found)
}

/// A config's new text, and what its tool's shell gets.
struct Edited {
    text: String,
    shell: Shell,
    notes: Vec<String>,
}

/// The text of `tool`'s config at `place`, now `text`, with the `keefast` server reaching
/// `target` with `token`, and for Codex its shell's variables, read back as the tool reads it: if
/// it doesn't hold the server as it should, as when the file names a key twice, an error.
fn edited(
    tool: Tool,
    place: &Place,
    text: Option<&str>,
    target: &Target,
    token: &str,
) -> Result<Edited, ConnectError> {
    let server = server(Some(tool), target, token)?;
    let expected = server.to_value();
    let variables = target.shell_variables(token);
    let mut notes = Vec::new();
    let mut shell = match tool.shell() {
        ShellSupport::Given => Shell::Given {
            file: place.path.clone(),
        },
        ShellSupport::NotGiven(reason) => Shell::NotGiven {
            reason: reason.to_owned(),
        },
    };
    let text = match place.format {
        Format::Json(dialect) => json::edit(
            text,
            dialect,
            &[Edit {
                at: SERVERS,
                key: SERVER_NAME,
                value: Some(server),
            }],
        )
        .map_err(unparseable(&place.path))?,
        Format::Toml => {
            let mut document = codex::parse(text).map_err(unparseable(&place.path))?;
            codex::set_server(&mut document, SERVER_NAME, Some(&server))
                .map_err(unparseable(&place.path))?;
            let mut with_shell = document.clone();
            match codex::set_shell_variables(&mut with_shell, &variables) {
                Ok(()) => {
                    document = with_shell;
                    if codex::shell_keeps_only_some(&document) {
                        notes.push(format!(
                            "Codex's shell_environment_policy.include_only keeps only the \
                             variables it names: add {TOKEN_VARIABLE} to it for its shell to \
                             get the token."
                        ));
                    }
                }
                Err(reason) => {
                    shell = Shell::NotGiven {
                        reason: format!("{} can't take it: {reason}", place.path.display()),
                    };
                }
            }
            document.to_string()
        }
    };
    let holds = server_in(Some(&text), place.format, &place.path)?;
    if holds.as_ref() != Some(&expected) {
        return Err(ConnectError::NotEditable {
            path: place.path.clone(),
        });
    }
    Ok(Edited { text, shell, notes })
}

/// Adds the `keefast` server reaching `target` with `token` to `tool`'s config under `home`, or
/// replaces the one there, keeping everything else; and gives the tool's shell the token where
/// the tool allows it. The new text is read as the tool reads it before it is written: if it
/// doesn't hold the server as it should, as when the file names a key twice, nothing is
/// written. The In-app host's command must be there.
///
/// A shell's variables that can't be given, as in a settings file that can't be read, don't
/// undo the server: the result says why the shell didn't get them.
pub fn connect(
    home: &Home,
    tool: Tool,
    target: &Target,
    token: &str,
) -> Result<Connected, ConnectError> {
    if let Target::InAppHost { command, .. } = target
        && !command.is_file()
    {
        return Err(ConnectError::NoCommand {
            path: command.clone(),
        });
    }
    let place = tool.place(home);
    let file = files::open(&place.path, &place.boundary)?;
    let replaced = match server_in(file.text.as_deref(), place.format, &place.path)? {
        None => Replaced::Nothing,
        Some(old) => token_in(&old).map_or(Replaced::WithoutToken, Replaced::Token),
    };
    let before = Before::of(home, tool, &place, file.text.as_deref())?;
    let variables = target.shell_variables(token);
    let Edited {
        text,
        mut shell,
        mut notes,
    } = edited(tool, &place, file.text.as_deref(), target, token)?;
    let mut backups = Vec::new();
    backups.extend(files::write(&file, &text, &home.backups_of(tool), true)?);
    if let Some(shell_place) = tool.shell_place(home) {
        match give_shell(home, tool, &shell_place, &variables) {
            Ok(backup) => {
                backups.extend(backup);
                shell = Shell::Given {
                    file: shell_place.path,
                };
            }
            Err(error) => {
                shell = Shell::NotGiven {
                    reason: error.to_string(),
                }
            }
        }
    }
    if let Target::HeadlessHost { ca: Some(ca), .. } = target {
        notes.push(format!(
            "{} itself must trust the CA in {} to reach the Headless host.",
            tool.name(),
            ca.display()
        ));
    }
    let written = if file.linked {
        files::readable(&file.real)
    } else {
        place.path.clone()
    };
    Ok(Connected {
        config: place.path,
        written,
        backups,
        replaced,
        shell,
        notes,
        before,
    })
}

/// Sets `variables` in the `env` of a JSON settings file, as Claude Code's shell reads them.
fn give_shell(
    home: &Home,
    tool: Tool,
    place: &Place,
    variables: &[(&str, Option<String>)],
) -> Result<Option<PathBuf>, ConnectError> {
    let Format::Json(dialect) = place.format else {
        unreachable!("a shell's own file is JSON")
    };
    let file = files::open(&place.path, &place.boundary)?;
    let edits: Vec<Edit<'_>> = variables
        .iter()
        .map(|(name, value)| Edit {
            at: ENV,
            key: name,
            value: value.clone().map(Json::Str),
        })
        .collect();
    let text =
        json::edit(file.text.as_deref(), dialect, &edits).map_err(unparseable(&place.path))?;
    let document = json::read(Some(&text), dialect).map_err(unparseable(&place.path))?;
    let holds = variables.iter().all(|(name, value)| {
        json::get(&document, ENV, name).and_then(Value::as_str) == value.as_deref()
    });
    if !holds {
        return Err(ConnectError::NotEditable {
            path: place.path.clone(),
        });
    }
    files::write(&file, &text, &home.backups_of(tool), true)
}

/// Takes the `keefast` server out of `tool`'s config under `home`, and the token and the other
/// variables Connect gives out of its shell's, if `ours` accepts the token they hold. A
/// `keefast` server holding another token, or none, is left as it is: it isn't the connection
/// being taken out. Each file is backed up before it is changed.
pub fn disconnect(home: &Home, tool: Tool, ours: &dyn Fn(&str) -> bool) -> Disconnected {
    restore(home, tool, ours, &Before::default())
}

/// Undoes `connected`, the Connect of `tool` under `home` with `token`: puts back the `keefast`
/// server its config held before, as it was written, or takes the server out if there was none,
/// and puts the shell's variables back as they were. Only keefast's entries are touched, and
/// only while they still hold `token`: anything else changed in the files since is kept, and a
/// `keefast` server holding another token is left as it is ([`Removal::Elsewhere`]). Each file is
/// backed up before it is changed.
pub fn put_back(home: &Home, tool: Tool, connected: &Connected, token: &str) -> Disconnected {
    restore(home, tool, &|held| held == token, &connected.before)
}

/// Takes keefast's entries out of `tool`'s files under `home` where `ours` accepts the token they
/// hold, putting back what `before` says was there.
fn restore(home: &Home, tool: Tool, ours: &dyn Fn(&str) -> bool, before: &Before) -> Disconnected {
    let place = tool.place(home);
    let is_ours = |token: Option<Zeroizing<String>>| token.is_some_and(|token| ours(&token));
    match place.format {
        Format::Json(dialect) => {
            let server = match &before.server {
                Some(Kept::Json(server)) => Some(server.clone()),
                _ => None,
            };
            let config = remove_from_json(
                home,
                tool,
                &place,
                dialect,
                SERVERS,
                &[(SERVER_NAME, server)],
                &|document| {
                    json::get(document, SERVERS, SERVER_NAME)
                        .map(|server| is_ours(token_in(server)))
                },
            );
            let shell = tool.shell_place(home).map(|shell_place| {
                let Format::Json(dialect) = shell_place.format else {
                    unreachable!("a shell's own file is JSON")
                };
                remove_from_json(
                    home,
                    tool,
                    &shell_place,
                    dialect,
                    ENV,
                    &SHELL_VARIABLES.map(|name| (name, before.shell(name))),
                    &|document| {
                        json::get(document, ENV, TOKEN_VARIABLE).map(|token| {
                            is_ours(token.as_str().map(|token| Zeroizing::new(token.to_owned())))
                        })
                    },
                )
            });
            Disconnected { config, shell }
        }
        Format::Toml => disconnect_codex(home, tool, &place, &is_ours, before),
    }
}

/// Sets each of `values` in the object at `at` of a JSON file, removing those that are `None`,
/// when `ours` says what is there is ours: `Some(true)`. `None` is nothing there.
fn remove_from_json(
    home: &Home,
    tool: Tool,
    place: &Place,
    dialect: Dialect,
    at: &[&str],
    values: &[(&str, Option<Json>)],
    ours: &dyn Fn(&serde_json::Map<String, Value>) -> Option<bool>,
) -> Removal {
    let removed = (|| {
        let file = files::open(&place.path, &place.boundary)?;
        if file.text.is_none() {
            return Ok(Removal::NotThere {
                file: place.path.clone(),
            });
        }
        let document =
            json::read(file.text.as_deref(), dialect).map_err(unparseable(&place.path))?;
        match ours(&document) {
            None => {
                return Ok(Removal::NotThere {
                    file: place.path.clone(),
                });
            }
            Some(false) => {
                return Ok(Removal::Elsewhere {
                    file: place.path.clone(),
                });
            }
            Some(true) => {}
        }
        let mut edits: Vec<Edit<'_>> = values
            .iter()
            .map(|(key, value)| Edit {
                at,
                key,
                value: value.clone(),
            })
            .collect();
        // An object left empty goes too, so the file is as it was before Connect added it.
        let removed = |key: &str| {
            values
                .iter()
                .any(|(name, value)| *name == key && value.is_none())
        };
        let emptied = json::get(&document, &at[..at.len() - 1], at[at.len() - 1])
            .and_then(Value::as_object)
            .is_some_and(|object| object.keys().all(|key| removed(key)));
        if emptied {
            edits.push(Edit {
                at: &at[..at.len() - 1],
                key: at[at.len() - 1],
                value: None,
            });
        }
        let text =
            json::edit(file.text.as_deref(), dialect, &edits).map_err(unparseable(&place.path))?;
        // What is left must not be ours, as when the file names a key twice.
        let left = json::read(Some(&text), dialect).map_err(unparseable(&place.path))?;
        if ours(&left) == Some(true) {
            return Err(ConnectError::NotEditable {
                path: place.path.clone(),
            });
        }
        let backup = files::write(&file, &text, &home.backups_of(tool), false)?;
        Ok(Removal::Removed {
            file: place.path.clone(),
            backup,
        })
    })();
    removed.unwrap_or_else(Removal::Failed)
}

fn disconnect_codex(
    home: &Home,
    tool: Tool,
    place: &Place,
    is_ours: &dyn Fn(Option<Zeroizing<String>>) -> bool,
    before: &Before,
) -> Disconnected {
    let file = match files::open(&place.path, &place.boundary) {
        Ok(file) => file,
        Err(error) => {
            return Disconnected {
                config: Removal::Failed(error),
                shell: None,
            };
        }
    };
    let not_there = || Removal::NotThere {
        file: place.path.clone(),
    };
    if file.text.is_none() {
        return Disconnected {
            config: not_there(),
            shell: Some(not_there()),
        };
    }
    let mut document = match codex::parse(file.text.as_deref()).map_err(unparseable(&place.path)) {
        Ok(document) => document,
        Err(error) => {
            return Disconnected {
                config: Removal::Failed(error),
                shell: None,
            };
        }
    };
    let server = match codex::server(&document, SERVER_NAME) {
        Ok(server) => server,
        Err(reason) => {
            return Disconnected {
                config: Removal::Failed(unparseable(&place.path)(reason)),
                shell: None,
            };
        }
    };
    let shell_token = codex::shell_variable(&document, TOKEN_VARIABLE)
        .ok()
        .flatten();
    let server_ours = server.as_ref().map(|server| is_ours(token_in(server)));
    let shell_ours = shell_token.map(|token| is_ours(Some(Zeroizing::new(token))));
    if server_ours == Some(true) {
        let server = match &before.server {
            Some(Kept::Toml(server)) => Some(server),
            _ => None,
        };
        if let Err(reason) = codex::put_server_item(&mut document, SERVER_NAME, server) {
            return Disconnected {
                config: Removal::Failed(unparseable(&place.path)(reason)),
                shell: None,
            };
        }
    }
    if shell_ours == Some(true) {
        let variables = SHELL_VARIABLES.map(|name| {
            let value = match before.shell(name) {
                Some(Json::Str(value)) => Some(value),
                _ => None,
            };
            (name, value)
        });
        let _ = codex::set_shell_variables(&mut document, &variables);
    }
    let outcome = |ours: Option<bool>, backup: &Option<PathBuf>| match ours {
        None => not_there(),
        Some(false) => Removal::Elsewhere {
            file: place.path.clone(),
        },
        Some(true) => Removal::Removed {
            file: place.path.clone(),
            backup: backup.clone(),
        },
    };
    if server_ours != Some(true) && shell_ours != Some(true) {
        return Disconnected {
            config: outcome(server_ours, &None),
            shell: Some(outcome(shell_ours, &None)),
        };
    }
    match files::write(&file, &document.to_string(), &home.backups_of(tool), false) {
        Ok(backup) => Disconnected {
            config: outcome(server_ours, &backup),
            shell: Some(outcome(shell_ours, &backup)),
        },
        Err(error) => Disconnected {
            config: Removal::Failed(error),
            shell: None,
        },
    }
}

/// The config `tool` would get, as text to add by hand: for another tool (`None`), the
/// `mcpServers` form most tools read. It holds the token.
pub fn snippet(tool: Option<Tool>, target: &Target, token: &str) -> Result<String, ConnectError> {
    let server = server(tool, target, token)?;
    if tool == Some(Tool::Codex) {
        let mut document = toml_edit::DocumentMut::new();
        codex::set_server(&mut document, SERVER_NAME, Some(&server))
            .expect("a new document takes a server");
        return Ok(document.to_string().trim_start().to_owned());
    }
    json::edit(
        None,
        Dialect::Strict,
        &[Edit {
            at: SERVERS,
            key: SERVER_NAME,
            value: Some(server),
        }],
    )
    .map_err(|reason| unreachable!("a new document takes a server: {reason}"))
}
