# Agents on this computer

An Agent running on the same machine as the keefast desktop app, such as Claude Code or Codex,
reaches the Vaults you have unlocked there through `keefast-agent` (ADR 0012). Nothing listens
on the network: `keefast-agent` talks to the app over a socket in your runtime directory
(`$XDG_RUNTIME_DIR/keefast/agent.sock`), or a named pipe on Windows, that only your user can
open.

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

The tools are those of a Headless host ([Running a Headless host](headless-host.md)):
`list_secrets`, `http_request`, `create_entry` and `reveal_secret`. While the app is closed,
or the Vault is locked, every call answers that keefast is locked; the Agent can't unlock it.
Agent calls don't count as your activity, so the Vault still locks when you are idle.

Prompts appear in the app, as coming from "this computer". To let an Agent work without them,
give its pairing a **Standing approval** on a Group of its scope, under Vault settings → Agents →
**Standing approvals…**: its `run` and `http_request` then use that Group's Entries, and its
subgroups', without asking, until the end date you chose or until you remove it. A program
keefast knows as a shell or an interpreter still asks unless you tick "also shells and
interpreters", and `reveal_secret` always asks. Taking a Group out of the pairing's scope removes
its approvals on the Groups it no longer reaches. A remembered deny for an Entry and program still wins. How a use is decided, and how
Standing approvals behave, is in [Running a Headless host](headless-host.md#working-unattended).

A use that nothing else answers follows the Vault's **Default agent policy**, under Vault
settings → Agents: **Ask me** (the default) or **Always deny**. It never allows anything by
itself. A Vault an older keefast set to always allow becomes, when keefast unlocks it, a Standing
approval for each Agent pairing on the outermost Groups it reaches, from its own subgroup to its
scope, with no end date and the shells box unticked, and its policy becomes ask, so its Agents
keep working; shells and interpreters then ask, including those keefast has listed since, such
as `cargo`. The change is autosaved like any other, and dated from when always allow was set, so
it never undoes a change you made since on another machine.

In the Entry editor, under **Agents**, you can allow or deny a program or host for a pairing
ahead of time, so that no prompt comes, or turn on **Always ask**, so that every use of that Entry
asks you, whatever a decision or a Standing approval allows, and never remembers the answer
([Always ask](headless-host.md#always-ask)).

What Agents asked for, and whether they got it, is under Vault settings → Agents → Activity…:
each Vault's own log, kept in keefast's data directory, never with a value. A use a Standing
approval allowed reads "by Standing approval".
