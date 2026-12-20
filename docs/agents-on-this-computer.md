# Agents on this computer

An Agent running on the same machine as the keefast desktop app, such as Claude Code or Codex,
reaches the Vaults you have unlocked there through `keefast-agent` (ADR 0012). Nothing listens
on the network: `keefast-agent` talks to the app over a socket in your runtime directory
(`$XDG_RUNTIME_DIR/keefast/agent.sock`), or a named pipe on Windows, that only your user can
open.

## Connect a tool

In Vault settings → Agents, choose the Agent group, then **Connect…** on the tool's row under
the AI tools. The dialog asks three things:

- **Vault**: any unlocked Vault with an Agent group; the one whose settings are open by default.
- **Pairing scope**: nothing ticked by default, so the tool reaches only its own subgroup of the
  Agent group. Tick Groups, or the Whole Vault, to give it more.
- **Unattended**: off by default, so each use asks you, or is refused unasked when the Vault's
  Default agent policy is Always deny. On, the pairing gets a Standing approval with no end date
  on its whole Pairing scope: its own subgroup and each Group ticked, or the Whole Vault; never on
  a Group inside another that gets one, since the nearest approval counts, nor on one Hidden from
  Agents. That is what the migration of always allow below gives too. An Entry marked Always ask still asks. The approval's "also shells and interpreters"
  box stays unticked, so shells and interpreters, `cargo` among them, still ask (or are refused
  under Always deny): tick it later under **Standing approvals…** if you want that.

keefast pairs the tool, named after it ("Claude Code", then "Claude Code 2" if that name is
taken; refused, naming the pairing, if another pairing's own subgroup was renamed to that name),
and writes a `keefast` MCP server into its config. The server runs `keefast-agent mcp`
with the token in `KEEFAST_AGENT_TOKEN`. keefast backs the config up first and changes nothing
else in it, its line endings and byte order mark included. On Linux and macOS a config it puts
the token in is left readable by you only: one it creates is `0600`, and one that was there loses
its group's and others' permissions, so `0644` becomes `0600`. A read-only config is still
replaced, as its directory is writable, and stays read-only for you (`0444` becomes `0400`).
Disconnect leaves the permissions it finds. Restart the tool, or reload its MCP servers, for it to
see keefast. Where the tool lets keefast, its shell gets the token too, so
`keefast-agent run` and `store` work from it.

| Tool | Config keefast writes | Its shell's token |
| --- | --- | --- |
| Claude Code | `~/.claude.json` (`$CLAUDE_CONFIG_DIR/.claude.json` if set) | `env` in `~/.claude/settings.json` |
| Codex | `~/.codex/config.toml` (`$CODEX_HOME`) | `[shell_environment_policy] set`, same file |
| Cursor | `~/.cursor/mcp.json` | not given: Cursor has no setting for it |
| VS Code (1.140 and later), Copilot CLI | `~/.copilot/mcp-config.json` (`$COPILOT_HOME`) | not given: it would reach every terminal |
| Gemini CLI | `~/.gemini/settings.json` (`$GEMINI_CLI_HOME`) | not given: with its redaction or strict sanitisation on, Gemini CLI strips `*TOKEN*` variables |
| Claude Desktop | `Claude/claude_desktop_config.json` in the OS's config directory | no shell |

The config directory is `~/.config` on Linux, `~/Library/Application Support` on macOS and
`%APPDATA%` on Windows. Where the shell isn't given the token, set `KEEFAST_AGENT_TOKEN` yourself
to the token in the tool's config.

**Backups.** Before changing a file, keefast copies it to
`<data directory>/keefast/connect-backups/<tool>/<file name>.<UTC time>`, such as
`~/.local/share/keefast/connect-backups/cursor/mcp.json.20261216T214500Z`, readable only by you,
and the result names each one. It keeps the five newest of each file. The names don't end in
`.json` or `.toml`, so no tool loads one as config. A backup holds the whole file: other servers'
secrets, and in `~/.claude.json` your Claude account's details. Disconnect doesn't remove them:
delete them yourself once you don't need them.

**What keefast refuses.** A config it can't parse is left alone: fix it, or move it aside, and
connect again. So is one that names `keefast`, or its servers, twice: keefast reads what it would
write as the tool reads it, and writes nothing unless the tool would see its server. A config
that is a link leading outside your home directory isn't written; one leading elsewhere inside
it is, and the result names the file the token went to. A file the tool changed while keefast
was writing isn't overwritten: connect again.

**A keefast server already there.** Before you confirm, the dialog says what its config holds and
what Connect does with it. An Agent pairing's token, of another unlocked Vault, is replaced, and
that pairing is revoked once the new one is written. A Gateway pairing's token is replaced in the
config, and the Gateway stays paired. A token no unlocked Vault has, or no token at all, as in a
server written by hand, is replaced.

**Connecting again.** A tool already connected to the same Vault keeps its pairing and token:
the pairing gets the scope you chose, and its Standing approvals become exactly what Unattended
gives, none when it is off. A tool connected to another unlocked Vault is moved: the new pairing
is written, then the old one is revoked.

**Disconnect** on the tool's row revokes its pairing, then takes the `keefast` server, and its
shell's token, out of the tool's files, if they still hold that pairing's token. Its subgroup and
Entries stay.

**Another tool.** Connect… under Another tool pairs it by the name you give and shows the
`mcpServers` snippet to add to its config, with the token, once.

**keefast from Nix.** A Nix install runs keefast from the Nix store, whose `keefast-agent` is gone
once keefast is updated and the old build is collected. A config names instead the first
`keefast-agent` on keefast's `PATH` outside the store, such as `/run/current-system/sw/bin` or
`~/.nix-profile/bin`, which follow updates: install keefast with `environment.systemPackages` or
`home.packages`. Without one, keefast writes no config: it pairs the tool and shows its snippet,
which runs `keefast-agent` from the tool's own `PATH`.

**Where keefast looks.** `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME` and `GEMINI_CLI_HOME`
are read from keefast's own environment. keefast started from your desktop may not have ones you
set in a shell profile: start it from that shell, or set them for your session.

**On an Agent host instead.** When this desktop is an [Approver](headless-host.md#approvers)
for a Headless host, the dialog asks first where to connect the tool: **This computer**, or the
host. With a host, keefast asks it for a pairing as
[`keefast-agent connect`](headless-host.md#connecting-a-tool-from-another-machine) does, and shows
a code. The request comes to keefast's own Approver dialog, marked as started from this keefast,
where there is no code to type: keefast sends it with the approval, and the host checks it. There
you choose the Pairing scope, Unattended and, with it, "also shells and interpreters". To approve it
on another Approver of the host instead, type the code the Connect dialog shows. Once approved, keefast writes the tool's config to reach the host, with
`KEEFAST_AGENT_URL` and, for a host with its own certificate, `KEEFAST_AGENT_CA`, then tells the
host, which makes the pairing only then. Denied or not approved within a minute, nothing is
written; Cancel while it waits denies the request, and whatever is approved after is neither
written nor paired. What the tool's config holds already is said before connecting, as for a
Vault here: an Agent pairing of an unlocked Vault on this computer is revoked once the host has
made the new one, a Gateway pairing is left, and a pairing of the host itself stays, named once
connected, for you to revoke there. The token the config held before never goes to the host:
only its SHA-256 does, for the host to recognise its own. If the host refuses to make the
pairing, keefast puts back what the config held before; if the host's answer is lost, keefast
leaves the config as written and says how to check on the host whether the pairing exists.
Claude Desktop can't reach a host elsewhere, so it is offered only this computer.

On a machine without the desktop app, run `keefast-agent connect` there: see
[Connecting a tool from another machine](headless-host.md#connecting-a-tool-from-another-machine).

## By hand

1. In Vault settings → Agents, choose the Agent group and pair the Agent, choosing its scope:
   the Groups it may read besides its own subgroup, or the Whole Vault. Copy its token. To keep
   a Group out of every pairing's reach whatever its scope says, right-click it in the sidebar
   and tick **Hidden from Agents**; for one Entry, use the switch in its Agents section. Both
   show once the Vault has an Agent group or a pairing, and an Entry's only once it is saved:
   until it is marked, a new Entry in a pairing's scope is reachable like any other.
2. Add keefast to the Agent as an MCP server that runs `keefast-agent mcp` with the token:

   ```sh
   claude mcp add keefast --env KEEFAST_AGENT_TOKEN=kfa_... -- keefast-agent mcp
   ```

   From an AppImage, the command is `~/.local/share/keefast/keefast-agent`. The MSI puts
   `keefast-agent` on your `PATH`.
3. Give the Agent's shell the same `KEEFAST_AGENT_TOKEN`, without `KEEFAST_AGENT_URL`, so
   `keefast-agent run` and `keefast-agent store` reach the app too.

## What the Agent gets

The tools are those of a Headless host ([Running a Headless host](headless-host.md)):
`list_secrets`, `http_request`, `create_entry` and `reveal_secret`. While the app is closed,
or the Vault is locked, every call answers that keefast is locked; the Agent can't unlock it.
Agent calls don't count as your activity, so the Vault still locks when you are idle.

Prompts appear in the app, as coming from "this computer". At most 4 of one pairing's prompts
wait at once: past that, a use that would ask is refused at once, and you aren't shown it; the
Agent is told to try again once you have answered. To let an Agent work without them,
give its pairing a **Standing approval** on a Group of its scope, under Vault settings → Agents →
**Standing approvals…**: its `run` and `http_request` then use that Group's Entries, and its
subgroups', without asking, until the end date you chose or until you remove it. A program
keefast knows as a shell or an interpreter still asks unless you tick "also shells and
interpreters", and `reveal_secret` always asks. Taking a Group out of the pairing's scope removes
its approvals on the Groups it no longer reaches. A remembered deny for an Entry and program
still wins. How a use is decided, and how Standing approvals behave, is in
[Running a Headless host](headless-host.md#working-unattended).

A use that nothing else answers follows the Vault's **Default agent policy**, under Vault
settings → Agents: **Ask me** (the default) or **Always deny**. It never allows anything by
itself. A Vault an older keefast set to always allow becomes, when keefast unlocks it, a Standing
approval for each Agent pairing on the outermost Groups it reaches, from its own subgroup to its
scope, with no end date and the shells box unticked, and its policy becomes ask, so its Agents
keep working; shells and interpreters then ask, including those keefast has listed since, such
as `cargo`. The change is autosaved like any other, and dated from when always allow was set, so
it never undoes a change you made since on another machine.

An Agent writes only in its own subgroup unless you turn on **May write in its scope** in its
row's **Access…**, beside **Creates Entries in its own subgroup**, which it needs. Then
`create_entry` (with a `group`) and `keefast-agent store` also create Entries in any Group of its
scope and change fields of Entries it reaches, each change kept in the Entry's history. Such a
write goes ahead unattended under a Standing approval on its Group; otherwise it asks you, or is
refused if the Default agent policy is Always deny. An Entry marked Always ask asks every time it
is written, even in the own subgroup. The prompt names the Entry or the Group and the fields,
never a value, and never offers to remember: an allow or deny remembered for a program doesn't
apply to writes. Whatever its Standing approvals, it writes nowhere under the Agent group but
its own subgroup, never changes an Entry's URLs outside its own subgroup, and a change there that
would push versions out of the Entry's history always asks, saying how many go and whether the
change can be undone from history at all.
Groups and Entries Hidden from Agents are never written, and nothing is ever deleted
([Writing anywhere in its scope](headless-host.md#writing-anywhere-in-its-scope)).

In the Entry editor, under **Agents**, you can allow or deny a program or host for a pairing
ahead of time, so that no prompt comes, or turn on **Always ask**, so that every use of that Entry
asks you, whatever a decision or a Standing approval allows, and never remembers the answer
([Always ask](headless-host.md#always-ask)).

What Agents asked for, and whether they got it, is under Vault settings → Agents → Activity…:
each Vault's own log, kept in keefast's data directory, never with a value. A use a Standing
approval allowed reads "by Standing approval".
