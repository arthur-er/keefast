// The mock's Agent commands on a Vault: Agent and Gateway pairings, Standing approvals,
// Connect, and an Entry's Agent access.

import type { Commands } from "@/api/backend";
import type { AiTool, AiToolConnection, AiToolView, HeldBy } from "@/bindings";
import { command, MockError } from "../command";
import type { MockContext } from "../context";
import type { MockAgentPairing, MockGroup, MockVault } from "../data";
import { descendants, group, inBin } from "../model";
import { isShellOrInterpreter, programName } from "../programs";

/** The tools Connect writes the config of, as a Linux desktop has them (Connect). */
export const AI_TOOLS: Omit<AiToolView, "connection">[] = [
  { tool: "claudeCode", name: "Claude Code", configPath: "/home/you/.claude.json", shellNotGiven: null },
  { tool: "codex", name: "Codex", configPath: "/home/you/.codex/config.toml", shellNotGiven: null },
  { tool: "cursor", name: "Cursor", configPath: "/home/you/.cursor/mcp.json", shellNotGiven: "Cursor has no setting that gives its agent's terminal a variable: its agent inherits Cursor's own environment." },
  { tool: "vsCode", name: "VS Code", configPath: "/home/you/.copilot/mcp-config.json", shellNotGiven: "VS Code's MCP config can't give its agent's terminal a variable, and its terminal settings would give the token to every terminal you open." },
  { tool: "geminiCli", name: "Gemini CLI", configPath: "/home/you/.gemini/settings.json", shellNotGiven: "Gemini CLI removes variables named like *TOKEN* from the environment of the shell commands it runs, and reads only the first .env file it finds." },
  { tool: "claudeDesktop", name: "Claude Desktop", configPath: "/home/you/.config/Claude/claude_desktop_config.json", shellNotGiven: "Claude Desktop doesn't run shell commands on this computer." },
];

/** Where a tool's shell gets its token from, for the tools whose shell gets it. */
export const SHELL_FILES: Partial<Record<AiTool, string>> = {
  claudeCode: "/home/you/.claude/settings.json",
  codex: "/home/you/.codex/config.toml",
};

/** A host as keefast keeps it in an Entry's allowed hosts, roughly: lower case, without a scheme,
 * path or trailing dot; `null` when it isn't one or has a port. */
function mockHost(given: string): string | null {
  let host = given.trim().toLowerCase();
  const scheme = host.indexOf("://");
  if (scheme >= 0) host = host.slice(scheme + 3).split(/[/?#]/)[0]!;
  host = host.replace(/\.$/, "");
  const wildcard = host.startsWith("*.");
  const rest = wildcard ? host.slice(2) : host;
  if (/^\[[0-9a-f:.]+\]$/.test(rest) && !wildcard) return host;
  if (!/^[a-z0-9_-]+(\.[a-z0-9_-]+)*$/.test(rest)) return null;
  if (wildcard && !rest.includes(".")) return null;
  return host;
}

/** The Agent pairing `pairingId`, still paired. */
function agentPairing(v: MockVault, pairingId: string) {
  const pairing = v.agentPairings?.find((p) => p.id === pairingId && !p.gateway);
  if (!pairing) throw new MockError("invalid", "This Agent pairing was revoked.");
  return pairing;
}

/** The earliest live pairing made before `pairing` that `same` holds for, as `AgentSettings::of`
 * reads it (#270): earlier by when it was made, then by id. */
function earlierPairing(v: MockVault, pairing: MockAgentPairing, same: (p: MockAgentPairing) => boolean): MockAgentPairing | null {
  const made = (p: MockAgentPairing) => p.created ?? Number.NEGATIVE_INFINITY;
  const isEarlier = (p: MockAgentPairing) => made(p) < made(pairing) || (made(p) === made(pairing) && p.id < pairing.id);
  const earlier = [...(v.agentPairings ?? [])]
    .filter((p) => p.id !== pairing.id && isEarlier(p))
    .sort((a, b) => made(a) - made(b) || (a.id < b.id ? -1 : 1))
    .find(same);
  return earlier ?? null;
}

/** The name of the earlier pairing that holds the Group `pairing` was made with, while one
 * does: it needs a new subgroup, and reaches nothing there. */
export function needsNewSubgroup(v: MockVault, pairing: MockAgentPairing): string | null {
  return earlierPairing(v, pairing, (p) => p.group === pairing.group)?.name ?? null;
}

/** The name of the earlier pairing that has `pairing`'s name, while one does: it needs a new
 * name, and keeps its access. */
export function needsNewName(v: MockVault, pairing: MockAgentPairing): string | null {
  return earlierPairing(v, pairing, (p) => p.name === pairing.name)?.name ?? null;
}

/** The Groups `pairing` reaches: its own subgroup while in the Agent group, the Groups it was
 * given, and everything inside them, never the Recycle Bin, nor the Group it was made with while
 * it needs a new subgroup. */
function reachedGroups(v: MockVault, pairing: MockAgentPairing): Set<string> {
  const reached = new Set<string>();
  const left = needsNewSubgroup(v, pairing) !== null ? pairing.group : null;
  const walk = (g: MockGroup, inherited: boolean, inAgentGroup: boolean) => {
    if (g.id === v.recycleBin || g.id === left) return;
    const reads = inherited || pairing.scope.includes(g.id) || (inAgentGroup && g.id === pairing.group);
    if (reads) reached.add(g.id);
    for (const child of v.groups.filter((c) => c.parent === g.id)) walk(child, reads, inAgentGroup || g.id === v.agentGroup);
  };
  const root = v.groups.find((g) => g.parent === null);
  if (root) walk(root, false, false);
  return reached;
}

/** A pairing as the app shows it, without its kind: Gateways are listed apart. */
function pairingView(v: MockVault, pairing: MockAgentPairing) {
  return {
    id: pairing.id,
    name: pairing.name,
    group: pairing.group,
    needsNewSubgroup: needsNewSubgroup(v, pairing),
    needsNewName: needsNewName(v, pairing),
    scope: [...pairing.scope],
    canCreate: pairing.canCreate,
    mayWriteInScope: pairing.mayWriteInScope ?? false,
  };
}

/** Whether the Group `groupId`, or one above it, is marked Hidden from Agents. */
function inHiddenGroup(v: MockVault, groupId: string): boolean {
  const marked = v.hiddenFromAgents ?? [];
  for (let at = v.groups.find((g) => g.id === groupId); at; at = v.groups.find((g) => g.id === at!.parent)) {
    if (marked.includes(at.id)) return true;
  }
  return false;
}

/** Of `groups`, a pairing's own subgroup and its scope, those Unattended puts a Standing
 * approval on, as `unattended_scope` does: none Hidden from Agents, and none inside another of
 * them, since the nearest counts. */
function unattendedGroups(v: MockVault, groups: string[]): string[] {
  const kept = [...new Set(groups)].filter((group) => !inHiddenGroup(v, group));
  const above = (group: string) => {
    const out: string[] = [];
    for (let at = v.groups.find((g) => g.id === group)?.parent; at; at = v.groups.find((g) => g.id === at)?.parent) out.push(at);
    return out;
  };
  return kept.filter((group) => !above(group).some((up) => kept.includes(up)));
}

/** Whether the Entry `e` is Hidden from Agents: marked, or in a Group that is. */
/** The Groups of `v` marked Hidden from Agents, as Agent settings and a pairing request list them. */
export function markedHidden(v: MockVault): string[] {
  return scopeGroups(v)
    .map((g) => g.id)
    .filter((g) => (v.hiddenFromAgents ?? []).includes(g));
}

function hiddenFromAgents(v: MockVault, e: { id: string; group: string }): boolean {
  return (v.hiddenFromAgents ?? []).includes(e.id) || inHiddenGroup(v, e.group);
}

/** Every Group outside the Recycle Bin, in tree order from the root Group, with its path from
 * the root, as a Pairing scope picks them. */
export function scopeGroups(v: MockVault) {
  const out: { id: string; name: string; path: string; depth: number }[] = [];
  const walk = (g: MockGroup, path: string, depth: number) => {
    if (g.id === v.recycleBin) return;
    out.push({ id: g.id, name: g.name, path, depth });
    for (const child of v.groups.filter((c) => c.parent === g.id)) walk(child, path === "" ? child.name : `${path}/${child.name}`, depth + 1);
  };
  const root = v.groups.find((g) => g.parent === null);
  if (root) walk(root, "", 0);
  return out;
}

/** The Agent commands, over the mock's shared state. */
export function agentCommands(ctx: MockContext) {
  const { vault, entryOf, edited } = ctx;

  /** Pairs an Agent, or a Gateway, with its own subgroup of the Agent group by its name. */
  function createPairing(id: number, name: string, scope: string[], canCreate: boolean, gateway: boolean) {
    const v = vault(id);
    const trimmed = name.trim();
    if (!trimmed) throw new MockError("invalid", "Give this Agent a name.");
    if (trimmed.includes("/")) throw new MockError("invalid", "An Agent's name can't have a / in it: it names its subgroup.");
    if (!v.agentGroup) throw new MockError("invalid", "Choose the Agent group before pairing an Agent.");
    const pairings = (v.agentPairings ??= []);
    if (pairings.some((p) => p.name === trimmed)) throw new MockError("invalid", "This Vault already has a pairing with this name.");
    let own = v.groups.find((g) => g.parent === v.agentGroup && g.name === trimmed);
    if (!own) {
      own = { id: `g${ctx.state.nextId++}`, name: trimmed, parent: v.agentGroup };
      v.groups.push(own);
    }
    const pairing = { id: `ap${ctx.state.nextId++}`, name: trimmed, group: own.id, scope: [...new Set(scope)], canCreate, created: Math.floor(Date.now() / 1000), ...(gateway ? { gateway } : {}) };
    pairings.push(pairing);
    edited(v);
    const token = `kfa_${Array.from(crypto.getRandomValues(new Uint8Array(24)), (b) => b.toString(16).padStart(2, "0")).join("")}`;
    return { pairing: pairingView(v, pairing), token };
  }

  /** The pairing, in an unlocked Vault, whose token `tool`'s config "holds", if any. */
  function heldBy(tool: AiTool): HeldBy | null {
    const held = ctx.state.aiTools.get(tool);
    const owner = held && ctx.state.vaults.find((candidate) => candidate.id === held.vault && !candidate.locked);
    const pairing = owner?.agentPairings?.find((p) => p.id === held?.pairing);
    return owner && pairing ? { vault: owner.id, vaultName: owner.name, pairing: pairing.id, pairingName: pairing.name, gateway: pairing.gateway ?? false } : null;
  }

  function markHiddenFromAgents(v: MockVault, id: string, hidden: boolean) {
    const others = (v.hiddenFromAgents ?? []).filter((marked) => marked !== id);
    v.hiddenFromAgents = hidden ? [...others, id] : others;
    edited(v);
  }

  return {
    getAgentSettings: command((id) => {
      const v = vault(id);
      const agentGroup = v.agentGroup ? v.groups.find((g) => g.id === v.agentGroup) : undefined;
      return {
        agentGroup: agentGroup?.id ?? null,
        agentGroupName: agentGroup?.name ?? null,
        defaultAgentPolicy: v.agentPolicy ?? "ask",
        groups: scopeGroups(v),
        pairings: (v.agentPairings ?? []).filter((p) => !p.gateway).map((p) => pairingView(v, p)),
        gateways: (v.agentPairings ?? []).filter((p) => p.gateway).map((p) => pairingView(v, p)),
        hiddenGroups: markedHidden(v),
      };
    }),
    setAgentGroup: command((id, groupId) => {
      const v = vault(id);
      group(v, groupId);
      v.agentGroup = groupId;
      edited(v);
      return null;
    }),
    setDefaultAgentPolicy: command((id, policy) => {
      const v = vault(id);
      v.agentPolicy = policy;
      edited(v);
      return null;
    }),
    createAgentPairing: command((id, name, scope, canCreate) => createPairing(id, name, scope, canCreate, false)),
    createGatewayPairing: command((id, name, scope, canWrite) => createPairing(id, name, scope, canWrite, true)),
    setAgentPairingAccess: command((id, pairingId, scope, canCreate) => {
      const v = vault(id);
      const pairing = v.agentPairings?.find((p) => p.id === pairingId);
      if (!pairing) throw new MockError("invalid", "This Agent pairing was revoked.");
      // A narrower scope removes the Standing approvals on Groups it no longer reaches.
      const before = reachedGroups(v, pairing);
      pairing.scope = [...new Set(scope)];
      pairing.canCreate = canCreate;
      const after = reachedGroups(v, pairing);
      pairing.standingApprovals = pairing.standingApprovals?.filter((approval) => !before.has(approval.group) || after.has(approval.group));
      edited(v);
      return null;
    }),
    setPairingWritesInScope: command((id, pairingId, on) => {
      const v = vault(id);
      const pairing = v.agentPairings?.find((p) => p.id === pairingId);
      if (!pairing) throw new MockError("invalid", "This Agent pairing was revoked.");
      pairing.mayWriteInScope = on;
      edited(v);
      return null;
    }),
    getStandingApprovals: command((id, pairingId) => {
      const v = vault(id);
      const pairing = agentPairing(v, pairingId);
      const groups = scopeGroups(v);
      const reached = reachedGroups(v, pairing);
      const now = Date.now() / 1000;
      return [...(pairing.standingApprovals ?? [])]
        .sort((a, b) => groups.findIndex((g) => g.id === a.group) - groups.findIndex((g) => g.id === b.group))
        .map((approval) => ({
          group: approval.group,
          path: groups.find((g) => g.id === approval.group)?.path ?? null,
          inScope: reached.has(approval.group),
          readable: !approval.unreadable,
          endsAt: approval.unreadable ? null : approval.endsAt,
          ended: !approval.unreadable && approval.endsAt !== null && approval.endsAt <= now,
          shells: !approval.unreadable && approval.shells,
        }));
    }),
    setStandingApproval: command((id, pairingId, groupId, endsAt, shells) => {
      const v = vault(id);
      const pairing = agentPairing(v, pairingId);
      if (!reachedGroups(v, pairing).has(groupId))
        throw new MockError("invalid", "A Standing approval goes on a Group this Agent reaches: give it the Group first.");
      const others = (pairing.standingApprovals ?? []).filter((approval) => approval.group !== groupId);
      pairing.standingApprovals = [...others, { group: groupId, endsAt, shells }];
      edited(v);
      return null;
    }),
    removeStandingApproval: command((id, pairingId, groupId) => {
      const v = vault(id);
      const pairing = agentPairing(v, pairingId);
      pairing.standingApprovals = (pairing.standingApprovals ?? []).filter((approval) => approval.group !== groupId);
      edited(v);
      return null;
    }),
    renameMergedPairing: command((id, pairingId, name) => {
      const v = vault(id);
      const pairing = v.agentPairings?.find((p) => p.id === pairingId);
      if (!pairing) throw new MockError("invalid", "This Agent pairing was revoked.");
      const moves = needsNewSubgroup(v, pairing) !== null;
      if (!moves && needsNewName(v, pairing) === null) throw new MockError("invalid", "This pairing has its own subgroup and name already.");
      const trimmed = name.trim();
      if (!trimmed) throw new MockError("invalid", "Give this Agent a name.");
      if (trimmed.includes("/")) throw new MockError("invalid", "An Agent's name can't have a / in it: it names its subgroup.");
      const others = (v.agentPairings ?? []).filter((p) => p.id !== pairing.id);
      if (others.some((p) => p.name === trimmed)) throw new MockError("invalid", "This Vault already has a pairing with this name.");
      if (!moves) {
        // It keeps its own subgroup: only its name changes.
        pairing.name = trimmed;
        edited(v);
        return pairingView(v, pairing);
      }
      let own = v.groups.find((g) => g.parent === v.agentGroup && g.name === trimmed);
      const holder = own && others.find((p) => p.group === own!.id);
      if (holder) {
        const path = scopeGroups(v).find((g) => g.id === own!.id)?.path ?? trimmed;
        throw new MockError("invalid", `The Group “${path}” is the own subgroup of the pairing “${holder.name}”: give this pairing another name, or rename that Group first.`);
      }
      if (!own) {
        own = { id: `g${ctx.state.nextId++}`, name: trimmed, parent: v.agentGroup! };
        v.groups.push(own);
      }
      // Its approvals at or below the Group it leaves, and its decisions on the Entries there, go.
      const left = descendants(v, pairing.group);
      pairing.name = trimmed;
      pairing.group = own.id;
      pairing.standingApprovals = pairing.standingApprovals?.filter((approval) => !left.has(approval.group));
      v.agentDecisions = v.agentDecisions?.filter(
        (decision) => decision.pairing !== pairing.id || !v.entries.some((entry) => entry.id === decision.entry && left.has(entry.group)),
      );
      edited(v);
      return pairingView(v, pairing);
    }),
    revokeAgentPairing: command((id, pairingId) => {
      const v = vault(id);
      if (!v.agentPairings?.some((p) => p.id === pairingId)) throw new MockError("invalid", "This Agent pairing was revoked.");
      v.agentPairings = v.agentPairings.filter((p) => p.id !== pairingId);
      edited(v);
      return null;
    }),
    getAiTools: command((id) => {
      const v = vault(id);
      return AI_TOOLS.map((tool) => {
        const held = heldBy(tool.tool);
        const connection: AiToolConnection = !ctx.state.aiTools.has(tool.tool)
          ? { kind: "none" }
          : held && held.vault === v.id && !held.gateway
            ? { kind: "here", pairing: held.pairing, pairingName: held.pairingName }
            : { kind: "elsewhere", heldBy: held, hasToken: true };
        return { ...tool, connection };
      });
    }),
    connectAiTool: command((id, tool, name, scope, unattended) => {
      const v = vault(id);
      const known = AI_TOOLS.find((candidate) => candidate.tool === tool);
      const notes: string[] = [];
      const approve = (pairing: MockAgentPairing) => {
        pairing.standingApprovals = unattended
          ? unattendedGroups(v, [pairing.group, ...scope]).map((group) => ({ group, endsAt: null, shells: false }))
          : [];
      };
      const shellNote = known?.shellNotGiven
        ? `Its shell doesn't get KEEFAST_AGENT_TOKEN: ${known.shellNotGiven} For keefast-agent run and store, set it yourself to the token in its config.`
        : null;
      const written = (pairing: MockAgentPairing, configPath: string) => ({
        pairing: pairingView(v, pairing),
        configPath,
        linkTarget: null,
        backups: [`/home/you/.local/share/keefast/connect-backups/${tool.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)}/${configPath.split("/").at(-1)}.20261216T120000Z`],
        snippet: null,
        shellFile: known?.shellNotGiven ? null : (SHELL_FILES[tool] ?? null),
        notes: [...notes, ...(shellNote ? [shellNote] : [])],
      });
      const held = known ? heldBy(tool) : null;
      if (known && held && held.vault === v.id && !held.gateway) {
        const again = agentPairing(v, held.pairing);
        again.scope = [...new Set(scope)];
        approve(again);
        edited(v);
        notes.push(`It was connected to this Vault already: its pairing “${again.name}” now has what you chose.`);
        return written(again, known.configPath);
      }
      const taken = new Set((v.agentPairings ?? []).map((p) => p.name));
      let pairingName = known ? known.name : (name ?? "").trim();
      for (let n = 2; known && taken.has(pairingName); n++) pairingName = `${known.name} ${n}`;
      const created = createPairing(id, pairingName, scope, false, false);
      const pairing = agentPairing(v, created.pairing.id);
      if (unattended) approve(pairing);
      if (!known) {
        edited(v);
        return {
          pairing: pairingView(v, pairing),
          configPath: null,
          linkTarget: null,
          backups: [],
          snippet: JSON.stringify({ mcpServers: { keefast: { command: "/usr/bin/keefast-agent", args: ["mcp"], env: { KEEFAST_AGENT_TOKEN: created.token } } } }, null, 2),
          shellFile: null,
          notes: [`Give the tool's shell KEEFAST_AGENT_TOKEN=${created.token} too, so keefast-agent run and store reach keefast.`],
        };
      }
      // The pairing whose token the config held is revoked as the real one is: an Agent
      // pairing only, said the same way.
      if (ctx.state.aiTools.has(tool)) {
        if (!held) {
          notes.push("It replaced a keefast server whose token no unlocked Vault has: if a locked Vault has its pairing, revoke it there.");
        } else if (held.gateway) {
          notes.push(`Its config held the token of the Gateway pairing “${held.pairingName}” of ${held.vaultName}: the config no longer has it, and the Gateway is still paired.`);
        } else {
          const before = vault(held.vault);
          before.agentPairings = before.agentPairings?.filter((p) => p.id !== held.pairing);
          edited(before);
          notes.push(`It replaced the Agent pairing “${held.pairingName}” of ${held.vaultName}, which is revoked.`);
        }
      }
      ctx.state.aiTools.set(tool, { vault: v.id, pairing: pairing.id });
      edited(v);
      return written(pairing, known.configPath);
    }),
    disconnectAiTool: command((id, tool, pairingId) => {
      const v = vault(id);
      if (tool === "other") throw new MockError("invalid", "keefast didn't write this tool's config: revoke its pairing instead.");
      agentPairing(v, pairingId);
      v.agentPairings = v.agentPairings?.filter((p) => p.id !== pairingId);
      const held = ctx.state.aiTools.get(tool);
      if (held?.vault === v.id && held.pairing === pairingId) ctx.state.aiTools.delete(tool);
      edited(v);
      return { left: [] };
    }),
    getEntryAgentAccess: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      const pairings = (v.agentPairings ?? []).filter((p) =>
        !p.gateway &&
        !inBin(v, e.group) &&
        !hiddenFromAgents(v, e) &&
        [p.group, ...p.scope].some((g) => v.groups.some((x) => x.id === g) && descendants(v, g).has(e.group)),
      );
      const decisions = (v.agentDecisions ?? [])
        .filter((d) => d.entry === e.id)
        .flatMap((d) => {
          const pairing = v.agentPairings?.find((p) => p.id === d.pairing);
          if (!pairing) return [];
          const neverRemembered = d.kind === "program" && isShellOrInterpreter(d.name);
          return [{ pairing: pairing.id, pairingName: pairing.name, kind: d.kind, name: d.name, allow: d.allow, neverRemembered }];
        })
        .sort(
          (a, b) =>
            a.pairingName.localeCompare(b.pairingName) ||
            (a.kind === b.kind ? 0 : a.kind === "program" ? -1 : 1) ||
            a.name.localeCompare(b.name),
        );
      const allowedHosts = [...(v.agentAllowedHosts?.[e.id] ?? [])];
      const agentsMayReveal = (v.agentsMayReveal ?? []).includes(e.id);
      const alwaysAsk = (v.agentAlwaysAsk ?? []).includes(e.id);
      return { pairings: pairings.map((p) => pairingView(v, p)), decisions, allowedHosts, agentsMayReveal, alwaysAsk };
    }),
    rememberAgentDecision: command((id, entryId, pairingId, kind, given, allow) => {
      const [v, e] = entryOf(id, entryId);
      if (!v.agentPairings?.some((p) => p.id === pairingId)) throw new MockError("invalid", "This Agent pairing was revoked.");
      let name: string;
      if (kind === "program") {
        name = programName(given.trim());
        if (!name) throw new MockError("invalid", "Name the program, such as gh.");
        if (isShellOrInterpreter(name)) {
          throw new MockError("invalid", `${name} can run any program, as a shell or interpreter does, so keefast asks every time it is used and never remembers an answer.`);
        }
      } else {
        const host = mockHost(given);
        if (!host || host.startsWith("*.")) throw new MockError("invalid", "Name the host, such as api.github.com.");
        name = host;
      }
      const decisions = (v.agentDecisions ??= []);
      const known = decisions.find((d) => d.entry === e.id && d.pairing === pairingId && d.kind === kind && d.name === name);
      if (known) known.allow = allow;
      else decisions.push({ entry: e.id, pairing: pairingId, kind, name, allow });
      edited(v);
      return null;
    }),
    forgetAgentDecision: command((id, entryId, pairingId, kind, name) => {
      const [v, e] = entryOf(id, entryId);
      v.agentDecisions = (v.agentDecisions ?? []).filter(
        (d) => !(d.entry === e.id && d.pairing === pairingId && d.kind === kind && d.name === name),
      );
      edited(v);
      return null;
    }),
    setEntryAllowedHosts: command((id, entryId, hosts) => {
      const [v, e] = entryOf(id, entryId);
      const kept: string[] = [];
      for (const given of hosts) {
        const host = mockHost(given);
        if (!host) {
          throw new MockError(
            "invalid",
            `${given} isn't a host: write a host name such as api.github.com, *. and a domain for its subdomains, or an IP address, without a port.`,
          );
        }
        if (!kept.includes(host)) kept.push(host);
      }
      (v.agentAllowedHosts ??= {})[e.id] = kept;
      edited(v);
      return kept;
    }),
    setEntryAgentsMayReveal: command((id, entryId, mayReveal) => {
      const [v, e] = entryOf(id, entryId);
      const others = (v.agentsMayReveal ?? []).filter((marked) => marked !== e.id);
      v.agentsMayReveal = mayReveal ? [...others, e.id] : others;
      edited(v);
      return null;
    }),
    setEntryAlwaysAsk: command((id, entryId, alwaysAsk) => {
      const [v, e] = entryOf(id, entryId);
      const others = (v.agentAlwaysAsk ?? []).filter((marked) => marked !== e.id);
      v.agentAlwaysAsk = alwaysAsk ? [...others, e.id] : others;
      edited(v);
      return null;
    }),
    getEntryHiddenFromAgents: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      return { marked: (v.hiddenFromAgents ?? []).includes(e.id), byGroup: inHiddenGroup(v, e.group) };
    }),
    setEntryHiddenFromAgents: command((id, entryId, hidden) => {
      const [v, e] = entryOf(id, entryId);
      markHiddenFromAgents(v, e.id, hidden);
      return null;
    }),
    setGroupHiddenFromAgents: command((id, groupId, hidden) => {
      const v = vault(id);
      group(v, groupId);
      markHiddenFromAgents(v, groupId, hidden);
      return null;
    }),
  } satisfies Partial<Commands>;
}
