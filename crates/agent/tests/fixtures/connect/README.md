# Connect fixtures

Each tool's user-level MCP config, as its documentation shows one, for
`crates/agent/tests/connect.rs`. Each holds servers and settings of its own that Connect must
keep. Read 2026-12-16:

| Fixture | Tool | Source |
|---|---|---|
| `claude-code.claude.json` | Claude Code, `~/.claude.json` | code.claude.com/docs/en/mcp (`claude mcp add-json` examples), /en/claude-directory |
| `claude-code.settings.json` | Claude Code, `~/.claude/settings.json` | code.claude.com/docs/en/settings-reference (`env`) |
| `codex.config.toml` | Codex, `~/.codex/config.toml` | github.com/openai/codex, codex-rs/config/src/mcp_types_tests.rs and message-board-mcp/README.md |
| `cursor.mcp.json` | Cursor, `~/.cursor/mcp.json` | cursor.com/docs/mcp |
| `vscode.mcp-config.json` | VS Code, `~/.copilot/mcp-config.json` | github.com/microsoft/vscode-docs, docs/agents/reference/mcp-configuration.md (portable format). Comments and trailing commas are there to check they are kept: VS Code's own JSON files take them; whether Copilot's reader of this file does isn't documented. |
| `gemini-cli.settings.json` | Gemini CLI, `~/.gemini/settings.json` | github.com/google-gemini/gemini-cli, docs/reference/configuration.md and docs/tools/mcp-server.md |
| `claude-desktop.claude_desktop_config.json` | Claude Desktop | modelcontextprotocol.io, "Build an MCP server" |
| `codex.crlf.config.toml`, `vscode.crlf.mcp-config.json` | Codex, VS Code | `codex.config.toml` and `vscode.mcp-config.json` with Windows line endings (CRLF), as an editor on Windows saves them, to check Connect keeps them. |

JSON has no comments, so this file is where the JSON fixtures say where they come from.
