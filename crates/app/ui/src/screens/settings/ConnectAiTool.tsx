// Vault settings → Agents → AI tools (ADR 0016 "Narrow by default"): Connect pairs an AI tool
// with a Vault and writes the tool's MCP config, so that its agent reaches the In-app host
// through `keefast-agent mcp` with the pairing's token. The dialog asks for the Vault, the
// Pairing scope (nothing ticked: its own subgroup only) and Unattended, off by default: on, it
// gives a Standing approval on its own subgroup and the Groups of the scope, none Hidden from
// Agents or inside another, with no end date and the shells box unticked. Off, or for a
// shell, a use goes to the Vault's Default agent policy, which asks or denies. A tool keefast can't write the config of gets the snippet to add
// by hand. Before the user confirms, the dialog says what happens to a keefast server the
// config holds already, and whose pairing is revoked. Disconnect revokes the pairing and takes
// keefast out of the config.
//
// A tool that can reach a Headless host may be connected instead to an Agent host this desktop
// is an Approver for (ticket #225): the dialog asks the host for a pairing, as
// `keefast-agent connect` does, and writes the config once an Approver of the host approves:
// this desktop, which sends the request's code itself, or another, where the user types the code
// the dialog shows. The host's Approver answers the three questions, so
// the dialog doesn't ask them.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Copy, Plug, PlugZap, TriangleAlert } from "lucide-react";

import { api, errorMessage } from "@/api";
import { keys, useAgentHosts, useAgentSettings, useWorkspace } from "@/api/queries";
import type {
  AgentPolicy,
  AgentSettingsView,
  AiTool,
  AiToolConnection,
  AiToolView,
  ConnectedAiTool,
  ConnectedRemoteAiTool,
  GroupId,
  RequestedAiToolPairing,
  VaultId,
} from "@/bindings";
import { Button, Check, Dialog, Field, Input, Popover, PopoverTrigger, Segmented, Select, toast } from "@/kit";
import { useSecondsLeft } from "@/lib/now";
import { countdown } from "@/screens/dialogs/logic";

import { ConfirmPop } from "./ConfirmPop";
import { hiddenGroups } from "./hidden";
import { type ScopeSettings, ScopePicker } from "./PairingScope";
import { SHELLS_LABEL } from "./StandingApprovals";
import { Hl, SettingRow } from "./SettingsLayout";

const fail = (error: unknown) => toast(errorMessage(error), { icon: "error" });

export const AI_TOOLS_NOTE =
  "Connect pairs an AI tool with a Vault and writes keefast into its MCP config, so its agent reaches the In-app host through keefast-agent mcp. keefast backs the config up first, and changes nothing else in it.";
const OTHER_NOTE = "keefast pairs it and gives you the config to add to it by hand.";
const UNATTENDED_LABEL = "Unattended";

/** What Unattended off means: a use no Standing approval covers goes to the Vault's Default
 * agent policy, which asks or denies and never allows. */
export function unattendedOffText(policy: AgentPolicy): string {
  return policy === "alwaysDeny"
    ? "Off: this Vault's Default agent policy is Always deny, so each use of a secret is refused without asking you. Give it Standing approvals to let it work."
    : "Off: each use of a secret asks you first. You can give it Standing approvals later.";
}

/** What follows the Groups of a Standing approval Unattended gives: a shell or an
 * interpreter is left to the Default agent policy, as the shells box is unticked. */
function unattendedOnText(policy: AgentPolicy): string {
  const shells = policy === "alwaysDeny" ? "Shells and interpreters are still refused, as this Vault's Default agent policy is Always deny" : "Shells and interpreters still ask";
  return ` ${shells}: tick “${SHELLS_LABEL}” in its Standing approvals to let them through.`;
}

/** Each AI tool Connect writes the config of, and whether it is connected to `vault`. Read
 * again each time it is shown: a config may have been edited by hand meanwhile. */
export function useAiTools(vault: VaultId) {
  return useQuery({ queryKey: keys.aiTools(vault), queryFn: () => api.getAiTools(vault), refetchOnMount: "always" });
}

/** What a tool's row says about its config. */
export function connectionText(tool: AiToolView): string {
  switch (tool.connection.kind) {
    case "none":
      return `Not connected · ${tool.configPath}`;
    case "here":
      return `Connected as “${tool.connection.pairingName}” · ${tool.configPath}`;
    case "elsewhere": {
      const held = tool.connection.heldBy;
      const what = !tool.connection.hasToken
        ? "Its keefast server has no token, as one written by hand"
        : held === null
          ? "Its keefast server's token is no unlocked Vault's"
          : held.gateway
            ? `Its keefast server holds the Gateway pairing “${held.pairingName}”'s token`
            : `Connected to ${held.vaultName} as “${held.pairingName}”`;
      return `${what} · ${tool.configPath}`;
    }
    case "unreadable":
      return tool.connection.message;
  }
}

/** The rows of the AI tools card: each supported tool, then another tool. */
export function AiToolRows({ vault }: { vault: VaultId }) {
  const tools = useAiTools(vault).data;
  const [connecting, setConnecting] = useState<{ tool: AiTool; name: string; connection: AiToolConnection } | null>(null);
  return (
    <>
      {tools?.map((tool) => (
        <AiToolRow key={tool.tool} vault={vault} tool={tool} onConnect={() => setConnecting({ tool: tool.tool, name: tool.name, connection: tool.connection })} />
      ))}
      <SettingRow label="Another tool" desc={OTHER_NOTE}>
        <Button size="sm" onClick={() => setConnecting({ tool: "other", name: "another tool", connection: { kind: "none" } })}>
          <Plug /> <Hl>Connect…</Hl>
        </Button>
      </SettingRow>
      {connecting && (
        <ConnectDialog vault={vault} tool={connecting.tool} toolName={connecting.name} connection={connecting.connection} onClose={() => setConnecting(null)} />
      )}
    </>
  );
}

/** What connecting to `chosen` does to the `keefast` server a tool's config holds, seen from
 * Vault `vault`, `vaultName`, whose settings are open; null when it holds none. Said before the
 * user confirms. */
export function replacingText(connection: AiToolConnection, vault: VaultId, vaultName: string, chosen: VaultId): string | null {
  const held =
    connection.kind === "here"
      ? { vault, vaultName, pairingName: connection.pairingName, gateway: false }
      : connection.kind === "elsewhere"
        ? connection.heldBy
        : null;
  if (connection.kind === "none" || connection.kind === "unreadable") return null;
  if (connection.kind === "elsewhere" && !connection.hasToken)
    return "Its config has a keefast server with no token, as one written by hand: keefast replaces it.";
  if (held === null)
    return "Its config has a keefast server whose token is no unlocked Vault's: keefast replaces it. If a locked Vault has its pairing, revoke it there.";
  if (held.gateway)
    return `Its config holds the token of the Gateway pairing “${held.pairingName}” of ${held.vaultName}: keefast replaces it in the config, and leaves the Gateway paired.`;
  if (held.vault === chosen)
    return `It is connected to this Vault already, as “${held.pairingName}”: that pairing keeps its token, and gets the scope chosen here. Its Standing approvals become what Unattended gives: none when it is off.`;
  return `It is connected to ${held.vaultName} as “${held.pairingName}”: keefast revokes that pairing once the new one is written.`;
}

/** What connecting to the Agent host `hostName` does to the `keefast` server a tool's config
 * holds, seen from Vault `vault`, `vaultName`; null when it holds none. Said before the user
 * confirms, as for a Vault here. */
export function remoteReplacingText(connection: AiToolConnection, vault: VaultId, vaultName: string, hostName: string): string | null {
  if (connection.kind === "none" || connection.kind === "unreadable") return null;
  if (connection.kind === "elsewhere" && !connection.hasToken)
    return "Its config has a keefast server with no token, as one written by hand: keefast replaces it.";
  const held = connection.kind === "here" ? { vault, vaultName, pairingName: connection.pairingName, gateway: false } : connection.heldBy;
  if (held === null)
    return `Its config has a keefast server whose token is no unlocked Vault's here: keefast replaces it. If it is a pairing of ${hostName}, that pairing stays, its token only in the config's backup: keefast names it once connected, to revoke on the host.`;
  if (held.gateway)
    return `Its config holds the token of the Gateway pairing “${held.pairingName}” of ${held.vaultName}: keefast replaces it in the config, and leaves the Gateway paired.`;
  return `It is connected to ${held.vaultName} as “${held.pairingName}”: keefast revokes that pairing once ${hostName} makes the new one.`;
}

function AiToolRow({ vault, tool, onConnect }: { vault: VaultId; tool: AiToolView; onConnect: () => void }) {
  const [confirming, setConfirming] = useState(false);
  const connection = tool.connection;
  const disconnect = (pairing: string) => {
    setConfirming(false);
    api.disconnectAiTool(vault, tool.tool, pairing).then((done) => {
      if (done.left.length === 0) toast(`${tool.name} disconnected`, { icon: "check" });
      else toast(`${tool.name}'s pairing is revoked. ${done.left.join(" ")}`, { icon: "error" });
    }, fail);
  };
  return (
    <div className="set-row pair">
      <div className="pair-ico">{connection.kind === "unreadable" ? <TriangleAlert className="ico-sm" /> : connection.kind === "here" ? <PlugZap className="ico-sm" /> : <Plug className="ico-sm" />}</div>
      <div className="txt">
        <div className="lbl truncate">
          <Hl>{tool.name}</Hl>
        </div>
        <div className="desc pair-meta truncate" title={connectionText(tool)}>
          {connectionText(tool)}
        </div>
      </div>
      <div className="ctl">
        {connection.kind === "here" ? (
          <Popover open={confirming} onOpenChange={setConfirming}>
            <PopoverTrigger asChild>
              <Button size="sm">Disconnect</Button>
            </PopoverTrigger>
            <ConfirmPop title={`Disconnect ${tool.name}?`} action="Disconnect" onCancel={() => setConfirming(false)} onConfirm={() => disconnect(connection.pairing)}>
              keefast revokes its pairing “{connection.pairingName}”, then takes keefast out of {tool.configPath}. Its subgroup and Entries stay.
            </ConfirmPop>
          </Popover>
        ) : (
          <Button size="sm" disabled={connection.kind === "unreadable"} onClick={onConnect}>
            <Plug /> <Hl>Connect…</Hl>
          </Button>
        )}
      </div>
    </div>
  );
}

/** The Groups of `scope` by path, or null for the Whole Vault. */
function scopePaths(settings: ScopeSettings, scope: GroupId[]): string[] | null {
  const groups = scope.map((id) => settings.groups.find((group) => group.id === id)).filter((group) => group !== undefined);
  return groups.some((group) => group.depth === 0) ? null : groups.map((group) => group.path);
}

/** The Groups a Standing approval goes on when a tool connected with `scope` is Unattended, as
 * the backend's `unattended_scope` gives them: its own subgroup and the Groups of `scope`, none
 * Hidden from Agents, and none inside another that gets one, since only the nearest approval
 * counts. Its own subgroup, new, is in the Agent group, so it is inside a chosen Agent group or
 * one above it, and hidden with it. */
export function unattendedText(settings: ScopeSettings, scope: GroupId[]): string {
  const hidden = hiddenGroups(settings);
  const paths = scopePaths(
    settings,
    scope.filter((id) => !hidden.has(id)),
  );
  if (paths === null) return "A Standing approval on the Whole Vault";
  const outermost = paths.filter((path) => !paths.some((other) => other !== path && path.startsWith(`${other}/`)));
  const agents = settings.groups.find((group) => group.id === settings.agentGroup);
  const ownHidden = agents !== undefined && hidden.has(agents.id);
  const ownInside = agents !== undefined && outermost.some((path) => agents.path === path || agents.path.startsWith(`${path}/`));
  if (outermost.length === 0) return ownHidden ? NO_APPROVAL : "A Standing approval on its own subgroup";
  if (ownHidden || ownInside) return `A Standing approval on ${outermost.join(", ")}`;
  return `A Standing approval on its own subgroup and on ${outermost.join(", ")}`;
}

const NO_APPROVAL = "No Standing approval, as its own subgroup is Hidden from Agents";

/** What Unattended on covers, as Connect and an Agent host's pairing request say it: where its
 * Standing approvals go, with no end date, and what they let through, then `shells`, what
 * becomes of shells and interpreters, unless no approval goes anywhere. */
export function unattendedCoversText(settings: ScopeSettings, scope: GroupId[], shells: string): string {
  const groups = unattendedText(settings, scope);
  return groups === NO_APPROVAL
    ? `${groups}, and nothing else is chosen.`
    : `${groups}, with no end date: it uses secrets there without asking you, except an Entry marked Always ask, and never reveals one.${shells}`;
}

/** What the dialog says of Unattended on: where its Standing approvals go, and what they do. */
function unattendedOnHint(settings: AgentSettingsView, scope: GroupId[]): string {
  return unattendedCoversText(settings, scope, unattendedOnText(settings.defaultAgentPolicy));
}

/** What a tool just connected with `scope` reaches. Its own subgroup may be new, so it isn't
 * named by path. */
export function reachesText(settings: AgentSettingsView, scope: GroupId[]): string {
  const paths = scopePaths(settings, scope);
  if (paths === null) return "It reaches the Whole Vault.";
  if (paths.length === 0) return "It reaches its own subgroup only.";
  return `It reaches its own subgroup and ${paths.join(", ")}.`;
}

/** Asks for the Vault, the Pairing scope and Unattended, connects the tool, then says what
 * keefast wrote, or shows the snippet for another tool. */
export function ConnectDialog({
  vault,
  tool,
  toolName,
  connection = { kind: "none" },
  onClose,
}: {
  vault: VaultId;
  tool: AiTool;
  toolName: string;
  /** What its config holds now, seen from `vault`. */
  connection?: AiToolConnection;
  onClose: () => void;
}) {
  const vaults = (useWorkspace().data?.vaults ?? []).filter((candidate) => candidate.state === "unlocked");
  const knownHosts = useAgentHosts().data;
  // Claude Desktop starts its servers with no shell variables, so it can't reach a host elsewhere.
  const hosts = tool === "other" || tool === "claudeDesktop" ? [] : (knownHosts ?? []);
  const [host, setHost] = useState<string | null>(null);
  const [requested, setRequested] = useState<(RequestedAiToolPairing & { deadline: number }) | null>(null);
  const left = useSecondsLeft(requested?.deadline ?? null);
  const [remote, setRemote] = useState<ConnectedRemoteAiTool | null>(null);
  const [chosen, setChosen] = useState<VaultId>(vault);
  const settings = useAgentSettings(chosen).data;
  const [name, setName] = useState("");
  const [scope, setScope] = useState<GroupId[]>([]);
  const [unattended, setUnattended] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [connected, setConnected] = useState<ConnectedAiTool | null>(null);
  const other = tool === "other";
  const vaultName = vaults.find((candidate) => candidate.id === chosen)?.name ?? "the Vault";
  const hereName = vaults.find((candidate) => candidate.id === vault)?.name ?? "this Vault";
  const hostName = hosts.find((known) => known.id === host)?.name ?? "the host";
  const replacing = host === null ? replacingText(connection, vault, hereName, chosen) : remoteReplacingText(connection, vault, hereName, hostName);
  const wholeVault = settings !== undefined && scopePaths(settings, scope) === null;
  const ready = host !== null || (settings !== undefined && settings.agentGroup !== null && (!other || name.trim() !== ""));

  const connect = async () => {
    setBusy(true);
    setError(null);
    try {
      if (host !== null) {
        const asked = await api.requestAiToolPairing(host, tool, "");
        setRequested({ ...asked, deadline: Date.now() + asked.secondsLeft * 1000 });
        try {
          setRemote(await api.finishAiToolPairing(asked.request));
        } finally {
          setRequested(null);
        }
      } else {
        setConnected(await api.connectAiTool(chosen, tool, other ? name : null, scope, unattended));
      }
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };
  const close = () => {
    if (requested !== null) void api.cancelAiToolPairing(requested.request).catch(() => {});
    onClose();
  };

  if (remote !== null) {
    return <ConnectedDialog toolName={toolName} vaultName={remote.hostName} settings={undefined} connected={remoteConnected(remote)} onClose={onClose} />;
  }

  if (requested !== null) {
    return (
      <Dialog
        open
        onOpenChange={(next) => next || close()}
        title={`Connect ${toolName} to ${requested.hostName}`}
        description={`Approve it here, with nothing to type, or type this code into another Approver of ${requested.hostName}. keefast writes the config once it is approved.`}
        footer={
          <Button variant="ghost" onClick={close}>
            Cancel
          </Button>
        }
      >
        <div className="flex flex-col items-center gap-2 py-2">
          <div className="mono text-2xl tracking-widest" aria-label="Code">
            {requested.code}
          </div>
          <div className="hint">
            {left === null ? "The request has expired unless an Approver just approved it." : `Waiting for an Approver: the request expires in ${countdown(left)}.`}
          </div>
        </div>
      </Dialog>
    );
  }

  if (connected !== null) {
    return <ConnectedDialog toolName={other ? name.trim() : toolName} vaultName={vaultName} settings={settings} connected={connected} onClose={onClose} />;
  }

  return (
    <Dialog
      open
      onOpenChange={(next) => next || onClose()}
      title={other ? "Connect another tool" : `Connect ${toolName}`}
      description={
        other
          ? "keefast pairs it with the Vault and gives you the config to add to it, with its token, once."
          : host !== null
            ? `keefast asks the Agent host for a pairing for ${toolName} and writes keefast into its MCP config once an Approver of the host approves.`
            : `keefast pairs ${toolName} with the Vault and writes keefast into its MCP config, so its agent reaches the In-app host while keefast runs.`
      }
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" disabled={busy || !ready} onClick={() => void connect()}>
            Connect
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-3"
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy && ready) void connect();
        }}
      >
        {hosts.length > 0 && (
          <Field label="Connect to">
            <Segmented
              label="Connect to"
              value={host ?? "here"}
              onValueChange={(next) => {
                setHost(next === "here" ? null : next);
                setError(null);
              }}
              options={[{ value: "here", label: "This computer" }, ...hosts.map((known) => ({ value: known.id, label: known.name }))]}
            />
          </Field>
        )}
        {host !== null && (
          <div className="hint">The host's Approver chooses its Pairing scope and Unattended when approving. A pairing it makes can't create Entries.</div>
        )}
        {host === null && (
        <>
        <Field label="Vault" error={settings && settings.agentGroup === null ? `Choose the Agent group of ${vaultName} first, in its settings.` : null}>
          <Select
            label="Vault"
            value={String(chosen)}
            onValueChange={(next) => {
              setChosen(Number(next));
              setScope([]);
            }}
            options={vaults.map((candidate) => ({ value: String(candidate.id), label: candidate.name }))}
          />
        </Field>
        {other && (
          <Field label="Name" htmlFor="ai-tool-name" hint="Its pairing's name, and its own subgroup's.">
            <Input id="ai-tool-name" autoFocus value={name} placeholder="Zed" onChange={(event) => setName(event.target.value)} />
          </Field>
        )}
        {settings && settings.agentGroup !== null && (
          <>
            <Field label="Pairing scope" hint={`Nothing ticked: only its own subgroup of ${settings.agentGroupName ?? "the Agent group"}. A Group brings its subgroups with it.`}>
              <ScopePicker settings={settings} own={null} scope={scope} onChange={setScope} />
            </Field>
            <div className="flex flex-col gap-1">
              <Check checked={unattended} onCheckedChange={setUnattended}>
                {UNATTENDED_LABEL}
              </Check>
              {unattended && wholeVault ? (
                <div className="set-note warn rounded-md" role="note">
                  <TriangleAlert />
                  <span>{unattendedOnHint(settings, scope)}</span>
                </div>
              ) : (
                <div className="hint">{unattended ? unattendedOnHint(settings, scope) : unattendedOffText(settings.defaultAgentPolicy)}</div>
              )}
            </div>
          </>
        )}
        </>
        )}
        {replacing !== null && (
          <div className="set-note warn rounded-md" role="note">
            <TriangleAlert />
            <span>{replacing}</span>
          </div>
        )}
        {error !== null && (
          <div className="error-msg" role="alert">
            {error}
          </div>
        )}
      </form>
    </Dialog>
  );
}

/** A tool connected to an Agent host, as the result dialog shows one connected here. */
function remoteConnected(remote: ConnectedRemoteAiTool): ConnectedAiTool {
  return {
    // Only its name is shown: the host keeps the rest.
    pairing: { id: "", name: remote.pairingName, group: "", scope: [], canCreate: false, mayWriteInScope: false, needsNewSubgroup: null, needsNewName: null },
    configPath: remote.configPath,
    snippet: null,
    linkTarget: remote.linkTarget,
    backups: remote.backups,
    shellFile: remote.shellFile,
    notes: remote.notes,
  };
}

/** What Connect did: the config written, or the snippet with the token, shown only now. */
function ConnectedDialog({
  toolName,
  vaultName,
  settings,
  connected,
  onClose,
}: {
  toolName: string;
  vaultName: string;
  settings: AgentSettingsView | undefined;
  connected: ConnectedAiTool;
  onClose: () => void;
}) {
  const reaches = settings ? ` ${reachesText(settings, connected.pairing.scope)}` : "";
  const copy = async (text: string) => {
    try {
      const copied = await api.copyText(text, true);
      toast(copied.clearsInSeconds !== null ? <>Config copied<span className="subtle"> · clipboard clears in</span></> : "Config copied", {
        icon: "clipboard",
        seconds: copied.clearsInSeconds ?? undefined,
      });
    } catch {
      toast("The config couldn't be copied: select it and copy it.", { icon: "error" });
    }
  };
  return (
    <Dialog
      open
      onOpenChange={(next) => next || onClose()}
      title={connected.configPath === null ? `${toolName} is paired` : `${toolName} is connected`}
      description={`Paired with ${vaultName} as “${connected.pairing.name}”.${reaches}`}
      footer={
        <Button variant="primary" autoFocus onClick={onClose}>
          Done
        </Button>
      }
    >
      <div className="flex flex-col gap-3">
        {connected.configPath !== null && (
          <div className="hint [overflow-wrap:anywhere]">
            keefast wrote its <code>keefast</code> server into <code>{connected.configPath}</code>
            {connected.linkTarget !== null && (
              <>
                , a link to <code>{connected.linkTarget}</code>, where the token now is
              </>
            )}
            . Restart {toolName}, or reload its MCP servers, for it to see keefast.
          </div>
        )}
        {connected.backups.length > 0 && (
          <div className="hint [overflow-wrap:anywhere]">
            {connected.backups.length === 1 ? "What the file held before is in " : "What the files held before is in "}
            {connected.backups.map((backup, index) => (
              <span key={backup}>
                {index > 0 && ", "}
                <code>{backup}</code>
              </span>
            ))}
            .
          </div>
        )}
        {connected.shellFile !== null && (
          <div className="hint">
            Its shell gets <code>KEEFAST_AGENT_TOKEN</code> from <code>{connected.shellFile}</code>, for keefast-agent run and store.
          </div>
        )}
        {connected.snippet !== null && (
          <>
            <div className="hint">Add this to the tool's MCP config. keefast shows its token only now: the Vault keeps only its hash.</div>
            <textarea className="input mono h-auto py-1.5 whitespace-pre" rows={9} spellCheck={false} readOnly aria-label="Config" value={connected.snippet} onFocus={(event) => event.currentTarget.select()} />
            <div>
              <Button onClick={() => void copy(connected.snippet ?? "")}>
                <Copy /> Copy
              </Button>
            </div>
          </>
        )}
        {connected.notes.map((note) => (
          <div key={note} className="hint [overflow-wrap:anywhere]">
            {note}
          </div>
        ))}
      </div>
    </Dialog>
  );
}
