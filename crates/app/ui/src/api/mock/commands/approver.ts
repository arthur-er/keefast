// The mock's Approver commands: the Agent hosts this desktop answers for, their prompts,
// pairing requests and consents.

import type { Commands } from "@/api/backend";
import type { AgentActivityRecord, AgentHostView, ConnectedRemoteAiTool } from "@/bindings";
import { normaliseCode } from "@/screens/dialogs/logic";
import { command, MockError } from "../command";
import type { MockContext } from "../context";
import { AI_TOOLS, markedHidden, scopeGroups, SHELL_FILES } from "./agents";

/** The code the mock's consent pages show. */
export const MOCK_CONSENT_CODE = "ABCDEFGH";

/** The build server's audit log, newest first: an Agent's run, http_request, create and denied
 * reveal, and a Gateway's resolves and writes with whom it said they were for. */
function mockActivity(): AgentActivityRecord[] {
  const now = Math.floor(Date.now() / 1000);
  const at = (minutesAgo: number) => now - minutesAgo * 60;
  const base = {
    pairing: "claude",
    kind: "agent",
    entryUuid: "e1",
    program: null,
    method: null,
    httpHost: null,
    field: null,
    reason: null,
    decidedBy: null,
    claimedFor: null,
    tool: null,
    source: null,
    approver: null,
  } as const;
  const request = { ...base, pairing: "Cursor", entryUuid: null, entryTitle: null, tool: "cursor", source: "100.64.0.12" } as const;
  const gateway = { ...base, pairing: "agentes-chat", kind: "gateway" } as const;
  return [
    { ...gateway, time: at(1), action: "resolve", entryTitle: "Vercel", outcome: "allowed", decidedBy: "standingApproval", claimedFor: { agent: "deployer", person: "arthur", run: "run_8f2c" } },
    { ...gateway, time: at(1), action: "resolve", entryTitle: "Bank", outcome: "allowed", reason: "allowed once at a prompt", decidedBy: "alwaysAsk", claimedFor: { agent: "accountant", person: null, run: "run_8f30" } },
    { ...base, time: at(1), action: "use", entryTitle: "prod-db-01", program: "psql", outcome: "allowed", decidedBy: "standingApproval" },
    { ...base, time: at(2), action: "reveal", entryTitle: "Wallet seed", field: "password", outcome: "denied", reason: "denied once at a prompt", decidedBy: "prompt" },
    { ...base, time: at(3), action: "http_request", entryTitle: "Cloudflare", method: "GET", httpHost: "api.cloudflare.com", outcome: "allowed", decidedBy: "standingApproval" },
    { ...gateway, time: at(5), action: "update_login", entryTitle: "Linear", outcome: "allowed", claimedFor: { agent: "researcher", person: null, run: null } },
    { ...gateway, time: at(6), action: "create_login", entryTitle: "Hacker News", outcome: "allowed", claimedFor: { agent: "researcher", person: "arthur", run: null } },
    { ...gateway, time: at(7), action: "resolve", entryUuid: null, entryTitle: null, outcome: "denied", reason: "not found" },
    { ...base, time: at(9), action: "create", entryTitle: "Fly.io deploy", outcome: "allowed" },
    { ...base, pairing: "", entryUuid: null, entryTitle: null, time: at(8), action: "pairing_request", outcome: "denied", reason: "3 pairing requests refused or left unanswered" },
    { ...request, time: at(10), action: "pair", outcome: "allowed", approver: "laptop" },
    { ...request, time: at(11), action: "pairing_request", outcome: "allowed", reason: "approved by an Approver", approver: "laptop" },
    { ...base, time: at(14), action: "http_request", entryTitle: "deploy token", method: "GET", httpHost: "api.github.com", outcome: "allowed", reason: "allowed once at a prompt", decidedBy: "prompt" },
    { ...base, time: at(15), action: "use", entryTitle: "deploy token", program: "gh", outcome: "allowed", reason: "allowed and remembered at a prompt", decidedBy: "prompt" },
    { ...base, time: at(20), action: "use", entryTitle: "deploy token", program: "gh", outcome: "allowed", decidedBy: "agentAccessDecision" },
    { ...base, pairing: "codex", time: at(40), action: "use", entryTitle: "publish", program: "bash", outcome: "denied", reason: "nobody answered the prompt in time", decidedBy: "prompt" },
    { ...base, time: at(41), action: "list", entryUuid: null, entryTitle: null, outcome: "allowed" },
  ];
}

/** The Approver commands, over the mock's shared state. */
export function approverCommands(ctx: MockContext) {
  const { changed, readable } = ctx;

  return {
    getAgentHosts: command(() => structuredClone(ctx.state.agentHosts)),
    getAgentActivity: command((host) => {
      const found = ctx.state.agentHosts.find((h) => h.id === host);
      if (!found) throw new MockError("notFound", "That Agent host is gone.");
      if (found.state === "disconnected") throw new MockError("unavailable", "The Agent host couldn't be reached, so its Activity can't be shown.");
      return mockActivity();
    }),
    getVaultAgentActivity: command((vault) => {
      if (!ctx.state.vaults.some((v) => v.id === vault)) throw new MockError("notFound", "That Vault isn't open.");
      return mockActivity();
    }),
    addAgentHost: command((name, url, token, certificate) => {
      const address = url.trim().replace(/\/+$/, "");
      if (token.trim().startsWith("kfa_"))
        throw new MockError("invalid", "That is an Agent pairing's token. Pair this desktop on the host with `keefast-agent pairing approver <name>`, and paste the token it prints.");
      if (!token.trim().startsWith("kfapprover_")) throw new MockError("invalid", "An Approver's token starts with kfapprover_: get one on the host with `keefast-agent pairing approver <name>`.");
      if (!/^https:\/\/.+/.test(address) && !/^http:\/\/(localhost|127\.|\[::1\])/.test(address))
        throw new MockError("invalid", "An Agent host on another machine needs an https:// address.");
      if (ctx.state.agentHosts.some((h) => h.url === address)) throw new MockError("conflict", "keefast is an Approver for that Agent host already.");
      if (certificate !== null && certificate.trim() !== "" && !certificate.includes("-----BEGIN CERTIFICATE-----"))
        throw new MockError("invalid", "keefast can't use that certificate: that isn't a certificate: give the host's certificate, or its CA's, as PEM (-----BEGIN CERTIFICATE-----).");
      const trustsOwnCertificate = certificate !== null && certificate.trim() !== "";
      const host: AgentHostView = { id: `h${ctx.state.nextId++}`, name: name.trim() || address.replace(/^https?:\/\//, "").split("/")[0]!, url: address, trustsOwnCertificate, state: "connecting", problem: null };
      ctx.state.agentHosts.push(host);
      changed();
      // "Connects" a moment later, as the real one does.
      setTimeout(() => {
        host.state = "connected";
        changed();
      }, 600);
      return structuredClone(host);
    }),
    removeAgentHost: command((id) => {
      ctx.state.agentHosts = ctx.state.agentHosts.filter((h) => h.id !== id);
      ctx.state.agentPrompts = ctx.state.agentPrompts.filter((p) => p.host !== id);
      ctx.state.agentConsents = ctx.state.agentConsents.filter((c) => c.host !== id);
      changed();
      return null;
    }),
    answerAgentPrompt: command((host, id) => {
      const before = ctx.state.agentPrompts.length;
      ctx.state.agentPrompts = ctx.state.agentPrompts.filter((p) => !(p.host === host && p.id === id));
      changed();
      if (ctx.state.agentPrompts.length === before) throw new MockError("conflict", "Another Approver answered first, or the request timed out.");
      return null;
    }),
    answerAgentPairingRequest: command((host, id, approve, code, name) => {
      const request = ctx.state.agentPairingRequests.find((r) => r.host === host && r.id === id);
      if (!request) throw new MockError("conflict", "That request was answered already, or it expired: run keefast-agent connect again.");
      // As the host does: approving takes the request's own code, which the app sends itself for
      // a request it started; five wrong ones deny it.
      const typed = request.startedHere ? request.code : code;
      if (approve && normaliseCode(typed) !== normaliseCode(request.code)) {
        request.wrongCodes += 1;
        if (request.wrongCodes < 5) throw new MockError("wrongCode", "That isn't the code keefast-agent connect printed: type the code it printed.");
        ctx.state.agentPairingRequests = ctx.state.agentPairingRequests.filter((r) => r !== request);
        changed();
        throw new MockError("conflict", "The code was typed wrong too many times, so keefast denied the request: run keefast-agent connect again.");
      }
      ctx.state.agentPairingRequests = ctx.state.agentPairingRequests.filter((r) => r !== request);
      ctx.state.requested.get(id)?.settle(approve ? name.trim() || request.name : null);
      changed();
      return null;
    }),
    requestAiToolPairing: command((host, tool, name) => {
      const known = ctx.state.agentHosts.find((h) => h.id === host);
      if (!known) throw new MockError("notFound", "That Agent host is gone.");
      if (tool === "other" || tool === "claudeDesktop")
        throw new MockError("invalid", "That tool can't reach an Agent host on another machine: connect it to a Vault on this computer instead.");
      if (known.state !== "connected") throw new MockError("unavailable", `No Approver is online to approve a pairing on ${known.name}: try again once one is.`);
      const toolName = AI_TOOLS.find((t) => t.tool === tool)?.name ?? "the tool";
      const id = `r${ctx.state.nextId++}`;
      // The host's Vault: the mock's one with an Agent group.
      const v = readable().find((x) => x.agentGroup) ?? readable()[0];
      const request = {
        id,
        host,
        hostName: known.name,
        code: "KQ7M-X2PD",
        tool,
        toolName,
        name: name.trim() || toolName,
        source: "100.64.0.12",
        groups: v ? scopeGroups(v) : [],
        agentGroup: v?.agentGroup ?? null,
        hiddenGroups: v ? markedHidden(v) : [],
        expires: Date.now() / 1000 + 60,
        startedHere: true,
        wrongCodes: 0,
      };
      ctx.state.requested.set(id, { tool, hostName: known.name, settle: () => {} });
      // This desktop is one of the host's Approvers: the request comes to it too.
      ctx.state.agentPairingRequests.push(request);
      changed();
      return { request: id, hostName: known.name, code: request.code, secondsLeft: 60 };
    }),
    finishAiToolPairing: command((id) => {
      const requested = ctx.state.requested.get(id);
      if (!requested) throw new MockError("notFound", "That pairing request is over: connect again.");
      return new Promise<ConnectedRemoteAiTool>((resolve, reject) => {
        requested.settle = (approved) => {
          ctx.state.requested.delete(id);
          if (approved === null) reject(new MockError("cancelled", "The pairing request was denied on the Approver, or its code was typed wrong too many times. Nothing was written."));
          else
            resolve({
              pairingName: approved,
              hostName: requested.hostName,
              configPath: AI_TOOLS.find((t) => t.tool === requested.tool)?.configPath ?? "",
              linkTarget: null,
              backups: [],
              shellFile: SHELL_FILES[requested.tool] ?? null,
              notes: [],
            });
        };
      });
    }),
    cancelAiToolPairing: command((id) => {
      ctx.state.agentPairingRequests = ctx.state.agentPairingRequests.filter((r) => r.id !== id);
      ctx.state.requested.get(id)?.settle(null);
      changed();
      return null;
    }),
    answerAgentConsent: command((host, id, approve, code, name) => {
      const consent = ctx.state.agentConsents.find((c) => c.host === host && c.id === id);
      if (!consent) throw new MockError("conflict", "That request was answered already, or it expired: connect again from the MCP client.");
      if (approve && code !== MOCK_CONSENT_CODE) throw new MockError("invalid", "That isn't the code the consent page shows.");
      if (approve && !consent.pairedAs && name.trim() === "") throw new MockError("invalid", "An Agent pairing needs a name.");
      ctx.state.agentConsents = ctx.state.agentConsents.filter((c) => c !== consent);
      changed();
      return null;
    }),
  } satisfies Partial<Commands>;
}
