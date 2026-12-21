// Vault settings → Agents (ADR 0012, ADR 0016): the Agent group, which holds each pairing's own
// subgroup, the Default agent policy, which asks or always denies and never allows, and the Agent
// pairings: each owns a subgroup by its name, reaches the Groups it was
// given as its Pairing scope, anywhere up to the Whole Vault, and may create Entries in its own.
// Pairing an Agent shows its bearer token once; the Vault keeps only its hash. Gateway pairings
// (ADR 0015), another program's vault such as agentes-chat's, are listed apart in their own
// section: made by hand only, never by OAuth, with the same scopes and a write right that lets
// them create and change logins in their own subgroup. Each Group a Gateway is given carries a
// Standing approval, so it resolves their values unattended, except an Entry marked Always ask.
// An Agent pairing's Standing approvals, which let it work unattended, open from its row
// (./StandingApprovals.tsx). Connect, which pairs an AI tool and writes its MCP config, lists the
// tools in a card of its own (./ConnectAiTool.tsx). A pairing that a Merge left sharing its own
// subgroup or its name with an earlier one needs a new subgroup (#270): its row says so, and
// gives it one under a new name.

import { type ReactNode, useState } from "react";
import { Bot, Copy, EyeOff, History, Plug, Plus, TriangleAlert, Waypoints } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { AgentPairingView, AgentPolicy, AgentSettingsView, GroupId, VaultId } from "@/bindings";
import { Button, Check, Dialog, Field, Input, Popover, PopoverTrigger, Segmented, toast } from "@/kit";

import { ActivityDialog } from "./AgentHostSettings";
import { AI_TOOLS_NOTE, AiToolRows } from "./ConnectAiTool";
import { ConfirmPop, RowPop } from "./ConfirmPop";
import { GroupPicker } from "./GroupPicker";
import { hiddenGroups } from "./hidden";
import { ScopePicker, scopeSummary } from "./PairingScope";
import { StandingApprovalsDialog, UnattendedLine } from "./StandingApprovals";
import { Hl, SettingRow, type SettingsSection } from "./SettingsLayout";

const fail = (error: unknown) => toast(errorMessage(error), { icon: "error" });

const SECTION_NOTE =
  "AI agents reach this Vault through keefast's MCP server. Each sees only its scope: its own subgroup and the Groups you give it, never the Recycle Bin, and never an Entry's notes.";
const GROUP_NOTE = "Each pairing gets its own subgroup of it, where what it creates is saved. What a pairing reaches is its scope, chosen for each one.";
const POLICY_NOTE =
  "When an Agent uses an Entry that no remembered decision or Standing approval covers. It never allows: give a pairing a Standing approval to let it work unattended.";
const POLICIES: readonly { value: AgentPolicy; label: string }[] = [
  { value: "ask", label: "Ask me" },
  { value: "alwaysDeny", label: "Always deny" },
];
const CREATE_LABEL = "Creates Entries in its own subgroup";
const CREATE_NOTE = "It can save secrets it mints, and set their fields. It never deletes, and its changes stay in each Entry's history.";
const GATEWAYS_NOTE =
  "Another program's vault, such as agentes-chat's, reading this Vault's logins and keys from the Groups you give it. Each of them carries a Standing approval, so it gets a value each time it uses one without asking you, except from an Entry marked Always ask, which asks every time. Every use is logged. A Headless host serving this Vault answers it.";
const SCOPE_NOTE = "Besides its own subgroup. A Group brings its subgroups with it.";
const AGENT_SCOPE_NOTE = `${SCOPE_NOTE} Taking a Group out removes its Standing approvals on the Groups it no longer reaches.`;
const GATEWAY_SCOPE_NOTE = `${SCOPE_NOTE} Each Group carries a Standing approval while it is in the scope: the Gateway resolves its values without asking, except an Entry marked Always ask.`;
const WRITE_LABEL = "Creates and changes logins in its own subgroup";
const WRITE_NOTE = "It can save logins its agents make and change their passwords. It never deletes, and its changes stay in each Entry's history.";

const IN_SCOPE_LABEL = "May write in its scope";
const IN_SCOPE_NOTE =
  "Also creates Entries in any Group it reaches and changes fields of the Entries there, never one Hidden from Agents. Each such write asks you unless a Standing approval covers its Group, and an Always ask Entry always asks. It never deletes, and its changes stay in each Entry's history.";
const GATEWAY_IN_SCOPE_NOTE =
  "Also creates logins in any Group it reaches and changes the logins it lists, never one Hidden from Agents, without asking, as its Groups' Standing approvals allow. An Always ask Entry is never written by it. Its changes stay in each Entry's history.";
const IN_SCOPE_OFF_NOTE = "Turn on writing in its own subgroup first.";

const NEW_SUBGROUP_NOTE =
  "Two copies of this Vault each paired into one Group before they were merged. The pairing made first keeps it, and this one reaches nothing in that Group until it has its own. Give it a new name: it gets the subgroup of that name in the Agent group, a new one unless one is there that no pairing holds. Its token and scope stay; its Standing approvals and remembered decisions in the Group it leaves go.";
const NEW_NAME_NOTE =
  "Two copies of this Vault each paired under one name before they were merged. The pairing made first keeps the name, and prompts and the audit log tell pairings apart by it. This one keeps its subgroup, token and access: only its name changes. Its subgroup keeps its own name, so the Agent group may show two Groups by that name: rename one there if that's confusing.";

/** A pairing's own subgroup, or `null` while it needs a new one and has none. */
function ownGroup(pairing: AgentPairingView): GroupId | null {
  return pairing.needsNewSubgroup !== null ? null : pairing.group;
}

/** The line a pairing's row adds while a Merge left it needing a new subgroup, or else a new
 * name: which earlier pairing keeps its subgroup, or its name. */
export function mergedPairingText(pairing: AgentPairingView): string | null {
  if (pairing.needsNewSubgroup !== null) return `Needs a new subgroup: “${pairing.needsNewSubgroup}” holds its own`;
  if (pairing.needsNewName !== null) return `Needs a new name: “${pairing.needsNewName}” has it`;
  return null;
}

/** What an Agent pairing reaches, its own subgroup first, and where it writes. */
export function readsText(pairing: AgentPairingView, settings: AgentSettingsView): string {
  const reaches = scopeSummary(settings, ownGroup(pairing), pairing.scope);
  if (!pairing.canCreate) return reaches;
  return `${reaches} · ${pairing.mayWriteInScope ? "writes in its scope" : "creates Entries"}`;
}

/** What a Gateway pairing reaches, its own subgroup first, and where it writes. */
export function gatewayText(pairing: AgentPairingView, settings: AgentSettingsView): string {
  const writes = !pairing.canCreate ? "read only" : pairing.mayWriteInScope ? "writes logins in its scope" : "writes logins";
  return `${scopeSummary(settings, ownGroup(pairing), pairing.scope)} · ${writes}`;
}

/** The line a pairing's row adds while its own subgroup is Hidden from Agents, marked or below a
 * Group marked, such as the Agent group: it reads and writes nothing there until it is cleared. */
export function ownSubgroupHiddenText(pairing: AgentPairingView, settings: AgentSettingsView, kind: "agent" | "gateway"): string | null {
  if (pairing.needsNewSubgroup !== null || !hiddenGroups(settings).has(pairing.group)) return null;
  return `Its own subgroup is Hidden from Agents, so it reads and ${kind === "agent" ? "creates" : "writes"} nothing there`;
}

/** The own subgroup a pairing called `name` gets: the Agent group's subgroup by that name, if
 * one is there already, such as one a revoked pairing left. */
function ownSubgroup(settings: AgentSettingsView, name: string): GroupId | null {
  const agentGroup = settings.groups.find((group) => group.id === settings.agentGroup);
  if (!agentGroup || name.trim() === "") return null;
  const path = agentGroup.path === "" ? name.trim() : `${agentGroup.path}/${name.trim()}`;
  return settings.groups.find((group) => group.path === path)?.id ?? null;
}

export function agentsSection(vault: VaultId, settings: AgentSettingsView, vaultName: string): SettingsSection {
  return {
    id: "agents",
    name: "Agents",
    count: settings.pairings.length,
    desc: SECTION_NOTE,
    cards: [
      [
        {
          id: "agentGroup",
          search: `Agent group ${GROUP_NOTE} agents mcp ai subgroup`,
          render: () => (
            <SettingRow label="Agent group" desc={GROUP_NOTE}>
              <GroupPicker
                vault={vault}
                label="Agent group"
                value={settings.agentGroup}
                valueName={settings.agentGroupName}
                placeholder="Not chosen"
                menuLabel="Agents reach Entries here"
                binNote="The Agent group can't be in the Recycle Bin."
                onPick={(group) => void api.setAgentGroup(vault, group).catch(fail)}
              />
            </SettingRow>
          ),
        },
        {
          id: "agentPolicy",
          search: `Default agent policy ${POLICY_NOTE} ask deny unattended`,
          render: () => (
            <SettingRow label="Default agent policy" desc={POLICY_NOTE}>
              <Segmented
                label="Default agent policy"
                value={settings.defaultAgentPolicy}
                options={POLICIES}
                onValueChange={(policy) => void api.setDefaultAgentPolicy(vault, policy).catch(fail)}
              />
            </SettingRow>
          ),
        },
        {
          id: "pairAgent",
          search: "Pair an Agent token bearer mcp claude codex new pairing",
          render: () => <PairAgentRow vault={vault} settings={settings} />,
        },
        {
          id: "agentActivity",
          search: "Activity audit log Agents on this computer keefast-agent mcp list use denied",
          render: () => <ActivityRow vault={vault} vaultName={vaultName} />,
        },
      ],
      [
        {
          id: "aiTools",
          search: `AI tools Connect Disconnect Claude Code Codex Cursor VS Code Copilot Gemini CLI Claude Desktop another tool MCP config snippet Unattended ${AI_TOOLS_NOTE}`,
          render: () => (
            <>
              <div className="set-note">
                <Plug />
                <span>
                  <Hl>{AI_TOOLS_NOTE}</Hl>
                </span>
              </div>
              <AiToolRows vault={vault} />
            </>
          ),
        },
      ],
      settings.pairings.length > 0
        ? settings.pairings.map((pairing) => ({
            id: `agent-${pairing.id}`,
            search: `${pairing.name} Agent pairing scope groups whole vault creates entries revoke Standing approval unattended`,
            render: () => <AgentPairingRow vault={vault} settings={settings} pairing={pairing} />,
          }))
        : [{
            id: "noAgents",
            search: "No Agent is paired with this Vault",
            render: () => (
              <div className="set-row">
                <div className="txt">
                  <div className="desc mt-0 flex items-center gap-2">
                    <Bot className="ico-sm" /> No Agent is paired with this Vault.
                  </div>
                </div>
              </div>
            ),
          }],
    ],
  };
}

/** Vault settings → Gateways: the Gateway pairings, apart from the Agents. */
export function gatewaysSection(vault: VaultId, settings: AgentSettingsView): SettingsSection {
  return {
    id: "gateways",
    name: "Gateways",
    count: settings.gateways.length,
    desc: GATEWAYS_NOTE,
    cards: [
      [
        {
          id: "pairGateway",
          search: "Pair a Gateway agentes-chat token bearer vault source resolve new pairing",
          render: () => <PairGatewayRow vault={vault} settings={settings} />,
        },
      ],
      settings.gateways.length > 0
        ? settings.gateways.map((pairing) => ({
            id: `gateway-${pairing.id}`,
            search: `${pairing.name} Gateway pairing scope groups whole vault writes logins read only revoke`,
            render: () => <GatewayPairingRow vault={vault} settings={settings} pairing={pairing} />,
          }))
        : [{
            id: "noGateways",
            search: "No Gateway is paired with this Vault",
            render: () => (
              <div className="set-row">
                <div className="txt">
                  <div className="desc mt-0 flex items-center gap-2">
                    <Waypoints className="ico-sm" /> No Gateway is paired with this Vault.
                  </div>
                </div>
              </div>
            ),
          }],
    ],
  };
}

function PairGatewayRow({ vault, settings }: { vault: VaultId; settings: AgentSettingsView }) {
  const [open, setOpen] = useState(false);
  const ready = settings.agentGroup !== null;
  return (
    <SettingRow
      label="Pair a Gateway"
      desc={ready ? "Makes the Gateway its own subgroup and a token to connect with." : "Choose the Agent group first."}
    >
      <Button size="sm" disabled={!ready} onClick={() => setOpen(true)}>
        <Plus /> <Hl>Pair a Gateway…</Hl>
      </Button>
      {open && <PairGatewayDialog vault={vault} settings={settings} onClose={() => setOpen(false)} />}
    </SettingRow>
  );
}

function PairAgentRow({ vault, settings }: { vault: VaultId; settings: AgentSettingsView }) {
  const [open, setOpen] = useState(false);
  const ready = settings.agentGroup !== null;
  return (
    <SettingRow
      label="Pair an Agent"
      desc={ready ? "Makes the Agent its own subgroup and a token to connect with." : "Choose the Agent group first."}
    >
      <Button size="sm" disabled={!ready} onClick={() => setOpen(true)}>
        <Plus /> <Hl>Pair an Agent…</Hl>
      </Button>
      {open && <PairAgentDialog vault={vault} settings={settings} onClose={() => setOpen(false)} />}
    </SettingRow>
  );
}

/** This Vault's Activity in the in-app host: what Agents on this computer did with it. */
function ActivityRow({ vault, vaultName }: { vault: VaultId; vaultName: string }) {
  const [open, setOpen] = useState(false);
  return (
    <SettingRow label="Activity" desc="What Agents on this computer asked this Vault for, through keefast-agent, and whether they got it.">
      <Button size="sm" onClick={() => setOpen(true)}>
        <History /> <Hl>Activity…</Hl>
      </Button>
      {open && <ActivityDialog vault={{ id: vault, name: vaultName }} onClose={() => setOpen(false)} />}
    </SettingRow>
  );
}

/** Names the Agent and picks its scope, then shows its token, once. */
export function PairAgentDialog({ vault, settings, onClose }: { vault: VaultId; settings: AgentSettingsView; onClose: () => void }) {
  const [name, setName] = useState("");
  const [scope, setScope] = useState<GroupId[]>([]);
  const [canCreate, setCanCreate] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [token, setToken] = useState<string | null>(null);
  const own = ownSubgroup(settings, name);

  const create = async () => {
    setBusy(true);
    setError(null);
    try {
      const created = await api.createAgentPairing(vault, name, scope.filter((id) => id !== own), canCreate);
      setToken(created.token);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  if (token !== null) {
    return (
      <TokenDialog name={name} token={token} who="the Agent" onClose={onClose}>
        The Agent connects to keefast's MCP server with the header <code>Authorization: Bearer &lt;token&gt;</code>.
      </TokenDialog>
    );
  }

  return (
    <Dialog
      open
      onOpenChange={(next) => next || onClose()}
      title="Pair an Agent"
      description={`It gets its own subgroup of ${settings.agentGroupName ?? "the Agent group"}, by its name, and reaches the Entries there and in the Groups you give it.`}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" disabled={busy || name.trim() === ""} onClick={() => void create()}>
            Pair
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-3"
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy && name.trim() !== "") void create();
        }}
      >
        <Field label="Name" htmlFor="agent-name" error={error}>
          <Input id="agent-name" autoFocus value={name} placeholder="Claude Code on my laptop" invalid={error !== null} onChange={(event) => setName(event.target.value)} />
        </Field>
        <Field label="Scope" hint={SCOPE_NOTE}>
          <ScopePicker settings={settings} own={own} scope={scope} onChange={setScope} />
        </Field>
        <CreateCheck checked={canCreate} onChange={setCanCreate} />
      </form>
    </Dialog>
  );
}

/** A pairing just made, with its token, which keefast shows only now. */
function TokenDialog({ name, token, who, onClose, children }: { name: string; token: string; who: string; onClose: () => void; children: ReactNode }) {
  const copy = async () => {
    try {
      const copied = await api.copyText(token, true);
      toast(
        copied.clearsInSeconds !== null ? <>Token copied<span className="subtle"> · clipboard clears in</span></> : "Token copied",
        { icon: "clipboard", seconds: copied.clearsInSeconds ?? undefined },
      );
    } catch {
      toast("The token couldn't be copied: select it and copy it.", { icon: "error" });
    }
  };
  return (
    <Dialog
      open
      onOpenChange={(next) => next || onClose()}
      title={`“${name.trim()}” is paired`}
      description={`Give ${who} this token. keefast shows it only now: the Vault keeps only its hash.`}
      footer={
        <Button variant="primary" autoFocus onClick={onClose}>
          Done
        </Button>
      }
    >
      <div className="flex flex-col gap-3">
        <div className="hstack gap-2">
          <Input mono readOnly aria-label="Token" value={token} className="flex-1" onFocus={(event) => event.currentTarget.select()} />
          <Button onClick={() => void copy()}>
            <Copy /> Copy
          </Button>
        </div>
        <div className="hint">{children}</div>
      </div>
    </Dialog>
  );
}

/** Names the Gateway, picks its scope and whether it writes, then shows its token, once. */
export function PairGatewayDialog({ vault, settings, onClose }: { vault: VaultId; settings: AgentSettingsView; onClose: () => void }) {
  const [name, setName] = useState("");
  const [scope, setScope] = useState<GroupId[]>([]);
  const [canWrite, setCanWrite] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [token, setToken] = useState<string | null>(null);
  const own = ownSubgroup(settings, name);

  const create = async () => {
    setBusy(true);
    setError(null);
    try {
      const created = await api.createGatewayPairing(vault, name, scope.filter((id) => id !== own), canWrite);
      setToken(created.token);
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };

  if (token !== null) {
    return (
      <TokenDialog name={name} token={token} who="the Gateway" onClose={onClose}>
        In agentes-chat, connect a keefast vault source with the address of the Headless host serving this Vault and this token. It calls{" "}
        <code>/gateway/v1/</code> there with the header <code>Authorization: Bearer &lt;token&gt;</code>.
      </TokenDialog>
    );
  }

  return (
    <Dialog
      open
      onOpenChange={(next) => next || onClose()}
      title="Pair a Gateway"
      description={`It gets its own subgroup of ${settings.agentGroupName ?? "the Agent group"}, by its name, and reads the logins and keys there and in the Groups you give it, resolving their values without asking.`}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" disabled={busy || name.trim() === ""} onClick={() => void create()}>
            Pair
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-3"
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy && name.trim() !== "") void create();
        }}
      >
        <Field label="Name" htmlFor="gateway-name" error={error}>
          <Input id="gateway-name" autoFocus value={name} placeholder="agentes-chat" invalid={error !== null} onChange={(event) => setName(event.target.value)} />
        </Field>
        <Field label="Scope" hint={GATEWAY_SCOPE_NOTE}>
          <ScopePicker settings={settings} own={own} scope={scope} onChange={setScope} />
        </Field>
        <WriteCheck checked={canWrite} onChange={setCanWrite} />
      </form>
    </Dialog>
  );
}

/** Whether a Gateway pairing creates and changes logins in its own subgroup. */
function WriteCheck({ checked, onChange }: { checked: boolean; onChange: (on: boolean) => void }) {
  return (
    <div className="flex flex-col gap-1">
      <Check checked={checked} onCheckedChange={onChange}>
        {WRITE_LABEL}
      </Check>
      <div className="hint">{WRITE_NOTE}</div>
    </div>
  );
}

/** A paired Gateway: what it reads and whether it writes, which the user can change, and Revoke
 * once confirmed. */
function GatewayPairingRow({ vault, settings, pairing }: { vault: VaultId; settings: AgentSettingsView; pairing: AgentPairingView }) {
  const [reading, setReading] = useState(false);
  const [revoking, setRevoking] = useState(false);
  const revoke = () => {
    setRevoking(false);
    api.revokeAgentPairing(vault, pairing.id).then(() => toast(`Gateway “${pairing.name}” revoked`, { icon: "check" }), fail);
  };
  return (
    <div className="set-row pair">
      <div className="pair-ico">
        <Waypoints className="ico-sm" />
      </div>
      <div className="txt">
        <div className="lbl truncate">
          <Hl>{pairing.name}</Hl>
        </div>
        <div className="desc pair-meta truncate">{gatewayText(pairing, settings)}</div>
        <OwnSubgroupHidden text={ownSubgroupHiddenText(pairing, settings, "gateway")} />
        <MergedPairingLine pairing={pairing} />
      </div>
      <div className="ctl">
        <MergedPairingButton vault={vault} pairing={pairing} />
        <Popover open={reading} onOpenChange={setReading}>
          <PopoverTrigger asChild>
            <Button size="sm" variant="ghost">
              Access…
            </Button>
          </PopoverTrigger>
          <RowPop onClose={() => setReading(false)}>
            <h4>What “{pairing.name}” reaches</h4>
            <p>{GATEWAY_SCOPE_NOTE}</p>
            <ScopePicker
              settings={settings}
              own={ownGroup(pairing)}
              scope={pairing.scope}
              onChange={(scope) => void api.setAgentPairingAccess(vault, pairing.id, scope, pairing.canCreate).catch(fail)}
            />
            <WriteCheck
              checked={pairing.canCreate}
              onChange={(on) => void api.setAgentPairingAccess(vault, pairing.id, pairing.scope, on).catch(fail)}
            />
            <InScopeCheck vault={vault} pairing={pairing} gateway />
          </RowPop>
        </Popover>
        <Popover open={revoking} onOpenChange={setRevoking}>
          <PopoverTrigger asChild>
            <Button size="sm">Revoke</Button>
          </PopoverTrigger>
          <ConfirmPop title={`Revoke the Gateway “${pairing.name}”?`} action="Revoke" onCancel={() => setRevoking(false)} onConfirm={revoke}>
            Its token stops working as soon as the host serving this Vault has the change. Its subgroup and Entries stay.
          </ConfirmPop>
        </Popover>
      </div>
    </div>
  );
}

function OwnSubgroupHidden({ text }: { text: string | null }) {
  if (text === null) return null;
  return (
    <div className="desc pair-meta pair-hidden">
      <EyeOff className="ico-sm flex-none" aria-hidden />
      {text}
    </div>
  );
}

function MergedPairingLine({ pairing }: { pairing: AgentPairingView }) {
  const text = mergedPairingText(pairing);
  if (text === null) return null;
  return (
    <div className="desc pair-meta pair-hidden">
      <TriangleAlert className="ico-sm flex-none" aria-hidden />
      {text}
    </div>
  );
}

/** Renames a pairing a Merge left needing a new subgroup or a new name, to the name the user
 * types: one that needs a new subgroup gets the one by that name. Shown only while it needs
 * either. */
function MergedPairingButton({ vault, pairing }: { vault: VaultId; pairing: AgentPairingView }) {
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (pairing.needsNewSubgroup === null && pairing.needsNewName === null) return null;
  const subgroup = pairing.needsNewSubgroup !== null;
  const give = async () => {
    setBusy(true);
    setError(null);
    try {
      const renamed = await api.renameMergedPairing(vault, pairing.id, name);
      setOpen(false);
      toast(subgroup ? `“${renamed.name}” has its own subgroup` : `Renamed to “${renamed.name}”`, { icon: "check" });
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };
  return (
    <Popover
      open={open}
      onOpenChange={(next) => {
        setOpen(next);
        if (next) {
          setName("");
          setError(null);
        }
      }}
    >
      <PopoverTrigger asChild>
        <Button size="sm">{subgroup ? "New subgroup…" : "New name…"}</Button>
      </PopoverTrigger>
      <RowPop onClose={() => setOpen(false)}>
        <h4>{subgroup ? `A new subgroup for “${pairing.name}”` : `A new name for “${pairing.name}”`}</h4>
        <p>{subgroup ? NEW_SUBGROUP_NOTE : NEW_NAME_NOTE}</p>
        <form
          className="flex flex-col gap-3"
          onSubmit={(event) => {
            event.preventDefault();
            if (!busy && name.trim() !== "") void give();
          }}
        >
          <Field label="New name" htmlFor={`new-subgroup-${pairing.id}`} error={error}>
            <Input id={`new-subgroup-${pairing.id}`} autoFocus value={name} invalid={error !== null} onChange={(event) => setName(event.target.value)} />
          </Field>
          <div className="hstack justify-end">
            <Button size="sm" variant="ghost" type="button" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button size="sm" variant="primary" type="submit" disabled={busy || name.trim() === ""}>
              {subgroup ? "Give it this subgroup" : "Rename"}
            </Button>
          </div>
        </form>
      </RowPop>
    </Popover>
  );
}

/** A pairing's "may write in its scope" switch, with what it allows: off, and unchangeable, while
 * the pairing doesn't write in its own subgroup, since it writes nowhere then. */
function InScopeCheck({ vault, pairing, gateway }: { vault: VaultId; pairing: AgentPairingView; gateway: boolean }) {
  return (
    <div className="flex flex-col gap-1">
      <Check
        checked={pairing.canCreate && pairing.mayWriteInScope}
        disabled={!pairing.canCreate}
        onCheckedChange={(on) => void api.setPairingWritesInScope(vault, pairing.id, on).catch(fail)}
      >
        {IN_SCOPE_LABEL}
      </Check>
      <div className="hint">{!pairing.canCreate ? IN_SCOPE_OFF_NOTE : gateway ? GATEWAY_IN_SCOPE_NOTE : IN_SCOPE_NOTE}</div>
    </div>
  );
}

/** Whether a pairing creates Entries in its own subgroup, with what that lets it do. */
function CreateCheck({ checked, onChange }: { checked: boolean; onChange: (on: boolean) => void }) {
  return (
    <div className="flex flex-col gap-1">
      <Check checked={checked} onCheckedChange={onChange}>
        {CREATE_LABEL}
      </Check>
      <div className="hint">{CREATE_NOTE}</div>
    </div>
  );
}

/** A paired Agent: what it reads and whether it creates Entries, which the user can change, its
 * Standing approvals, and Revoke once confirmed. */
function AgentPairingRow({ vault, settings, pairing }: { vault: VaultId; settings: AgentSettingsView; pairing: AgentPairingView }) {
  const [reading, setReading] = useState(false);
  const [approving, setApproving] = useState(false);
  const [revoking, setRevoking] = useState(false);
  const revoke = () => {
    setRevoking(false);
    api.revokeAgentPairing(vault, pairing.id).then(() => toast(`Agent “${pairing.name}” revoked`, { icon: "check" }), fail);
  };
  return (
    <div className="set-row pair">
      <div className="pair-ico">
        <Bot className="ico-sm" />
      </div>
      <div className="txt">
        <div className="lbl truncate">
          <Hl>{pairing.name}</Hl>
        </div>
        <div className="desc pair-meta truncate">{readsText(pairing, settings)}</div>
        <OwnSubgroupHidden text={ownSubgroupHiddenText(pairing, settings, "agent")} />
        <MergedPairingLine pairing={pairing} />
        <UnattendedLine vault={vault} pairing={pairing.id} hidden={hiddenGroups(settings)} />
      </div>
      <div className="ctl">
        <MergedPairingButton vault={vault} pairing={pairing} />
        <Button size="sm" variant="ghost" onClick={() => setApproving(true)}>
          Standing approvals…
        </Button>
        {approving && <StandingApprovalsDialog vault={vault} settings={settings} pairing={pairing} onClose={() => setApproving(false)} />}
        <Popover open={reading} onOpenChange={setReading}>
          <PopoverTrigger asChild>
            <Button size="sm" variant="ghost">
              Access…
            </Button>
          </PopoverTrigger>
          <RowPop onClose={() => setReading(false)}>
            <h4>What “{pairing.name}” reaches</h4>
            <p>{AGENT_SCOPE_NOTE}</p>
            <ScopePicker
              settings={settings}
              own={ownGroup(pairing)}
              scope={pairing.scope}
              onChange={(scope) => void api.setAgentPairingAccess(vault, pairing.id, scope, pairing.canCreate).catch(fail)}
            />
            <CreateCheck
              checked={pairing.canCreate}
              onChange={(on) => void api.setAgentPairingAccess(vault, pairing.id, pairing.scope, on).catch(fail)}
            />
            <InScopeCheck vault={vault} pairing={pairing} gateway={false} />
          </RowPop>
        </Popover>
        <Popover open={revoking} onOpenChange={setRevoking}>
          <PopoverTrigger asChild>
            <Button size="sm">Revoke</Button>
          </PopoverTrigger>
          <ConfirmPop title={`Revoke the Agent “${pairing.name}”?`} action="Revoke" onCancel={() => setRevoking(false)} onConfirm={revoke}>
            Its token stops working at once. Its subgroup and Entries stay.
          </ConfirmPop>
        </Popover>
      </div>
    </div>
  );
}

