// Entry editor A's Agents section (ADR 0012): the Agent access decisions remembered for this
// Entry, one per Agent pairing and program (`keefast-agent run`) or host (`http_request`), and a
// way to allow or deny one ahead of time, so a Headless host doesn't have to ask an Approver.
// Answers remembered at an Approver's prompt show here too. Below them, the hosts
// `http_request` may send this Entry's secrets to at all: none until the user adds one. Last, the
// marks: Always ask (ADR 0016), which makes every use by any pairing ask, whatever the decisions
// above, a Standing approval or the Default agent policy say; "Agents may reveal", which lets
// `reveal_secret` hand a value to a model, asking each time; and Hidden from Agents. All are kept
// in the Vault, not in the Entry, so each change applies at once and makes no Entry history. A
// decision for a program keefast never remembers, as one that can run any program, was
// remembered before keefast knew it as one: its allow no longer applies and its deny still holds.
// The backend says which (`neverRemembered`), and the only change offered is forgetting it.
// An Entry Hidden from Agents shows only that mark (HiddenFromAgents.tsx): while it is, no pairing
// reaches it, so nothing else here applies; Always ask shows there too, only while it is on, and
// says it asks nothing while the Entry is hidden. Always ask is offered wherever Hidden from
// Agents is, by the same "Agents in use" rule, since it too applies to pairings connected later.

import { useState } from "react";
import { Bot, Globe, Plus, X } from "lucide-react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { api, errorMessage } from "@/api";
import { useAgentSettings } from "@/api/queries";
import type { AgentDecisionView, AgentUseKind, EntryDetail, EntryAgentAccess } from "@/bindings";
import { Badge, Button, Input, Select, Switch, toast } from "@/kit";

import { agentsInUse } from "@/screens/settings/hidden";

import { HiddenFromAgentsRow, HiddenFromAgentsSection, isHiddenFromAgents, useEntryHiddenFromAgents } from "./HiddenFromAgents";

export const entryAgentAccessKey = (entry: EntryDetail) => ["entryAgentAccess", entry.vault, entry.id] as const;

/** `entry` is `null` for a new Entry, which no Agent can have used yet. Shown for an Entry some
 * Agent pairing can use, or that has decisions left; otherwise, where Agents are in use in its
 * Vault, only its Hidden from Agents mark. */
export function AgentAccess({ entry }: { entry: EntryDetail | null }) {
  const access = useQuery({
    queryKey: entry ? entryAgentAccessKey(entry) : ["entryAgentAccess", "new"],
    queryFn: () => api.getEntryAgentAccess(entry!.vault, entry!.id),
    enabled: entry !== null,
  });
  const hidden = useEntryHiddenFromAgents(entry);
  const settings = useAgentSettings(entry?.vault);
  if (!entry || !access.data) return null;
  const { pairings, decisions, allowedHosts, agentsMayReveal, alwaysAsk } = access.data;
  if (isHiddenFromAgents(hidden.data)) {
    // Nothing reaches it, so Always ask asks nothing: shown only while on, to say so and clear it.
    return (
      <HiddenFromAgentsSection entry={entry}>
        {alwaysAsk && <AlwaysAskRow entry={entry} on hidden />}
      </HiddenFromAgentsSection>
    );
  }
  if (pairings.length === 0 && decisions.length === 0 && allowedHosts.length === 0 && !agentsMayReveal && !alwaysAsk) {
    // No pairing reaches it, but one may later: where Agents are in use, it can be marked now.
    return settings.data && agentsInUse(settings.data) ? (
      <HiddenFromAgentsSection entry={entry}>
        <AlwaysAskRow entry={entry} on={false} hidden={false} />
      </HiddenFromAgentsSection>
    ) : null;
  }
  return <AgentAccessSection entry={entry} access={access.data} />;
}

export function AgentAccessSection({ entry, access }: { entry: EntryDetail; access: EntryAgentAccess }) {
  const client = useQueryClient();
  const [adding, setAdding] = useState<AgentUseKind | null>(null);
  const refresh = () => client.invalidateQueries({ queryKey: entryAgentAccessKey(entry) });
  const run = async (change: () => Promise<unknown>) => {
    try {
      await change();
      await refresh();
      return true;
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
      return false;
    }
  };
  const remember = (pairing: string, kind: AgentUseKind, name: string, allow: boolean) =>
    run(() => api.rememberAgentDecision(entry.vault, entry.id, pairing, kind, name, allow));
  const forget = (decision: AgentDecisionView) =>
    run(() => api.forgetAgentDecision(entry.vault, entry.id, decision.pairing, decision.kind, decision.name));
  const setHosts = (hosts: string[]) => run(() => api.setEntryAllowedHosts(entry.vault, entry.id, hosts));
  const setMayReveal = (mayReveal: boolean) => run(() => api.setEntryAgentsMayReveal(entry.vault, entry.id, mayReveal));

  return (
    <div className="ee-sec">
      <div className="ee-sec-head">
        <h3>Agents</h3>
        <span className="n">{access.decisions.length}</span>
        {access.pairings.length > 0 && !adding && (
          <>
            <Button variant="ghost" size="sm" onClick={() => setAdding("program")}>
              <Plus /> Program
            </Button>
            <Button variant="ghost" size="sm" onClick={() => setAdding("host")}>
              <Plus /> Host
            </Button>
          </>
        )}
      </div>
      {access.decisions.length === 0 ? (
        <div className="ee-empty">
          No program or host is allowed or denied yet: {pairingNames(access)} can't use this Entry until you allow one.
        </div>
      ) : (
        access.decisions.map((decision) => (
          <div key={`${decision.pairing}:${decision.kind}:${decision.name}`} className="ee-att ee-agent">
            <span className="ee-att-ic">{decision.kind === "host" ? <Globe /> : <Bot />}</span>
            <span className="nm truncate">
              {decision.pairingName} <span className="subtle">{decision.kind === "host" ? "at" : "with"}</span>{" "}
              <code>{decision.name}</code>
              {decision.neverRemembered && (
                <span className="why truncate">
                  {decision.allow
                    ? `${decision.name} can run any program: this allow no longer applies.`
                    : `${decision.name} can run any program: this deny still holds.`}
                </span>
              )}
            </span>
            {decision.neverRemembered && decision.allow ? (
              <Badge tone="warn">Asks every time</Badge>
            ) : (
              <Badge tone={decision.allow ? "ok" : "danger"}>{decision.allow ? "Allowed" : "Denied"}</Badge>
            )}
            <span className="ee-att-acts">
              {/* keefast refuses to remember either answer for a program that can run any program. */}
              {!decision.neverRemembered && (
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => void remember(decision.pairing, decision.kind, decision.name, !decision.allow)}
                >
                  {decision.allow ? "Deny" : "Allow"}
                </Button>
              )}
              <Button variant="dangerGhost" size="sm" onClick={() => void forget(decision)}>
                Forget
              </Button>
            </span>
          </div>
        ))
      )}
      {adding && (
        <AddDecision
          access={access}
          kind={adding}
          onCancel={() => setAdding(null)}
          onDecide={async (pairing, name, allow) => {
            if (await remember(pairing, adding, name, allow)) setAdding(null);
          }}
        />
      )}
      {access.alwaysAsk && access.decisions.length > 0 && (
        <div className="ee-agent-note">
          Always ask is on: these Agent access decisions are kept, but every use asks you until you turn it off.
        </div>
      )}
      <AllowedHosts hosts={access.allowedHosts} onChange={setHosts} />
      <div className="ee-agent-reveal">
        <div className="min-w-0">
          <div className="ee-agent-hosts-head">Agents may reveal</div>
          <div className="ee-agent-note">
            Lets an Agent ask to see a value, for a secret that must be written into a file. Each time, keefast asks you,
            and if you allow it, the value itself reaches the model. Never remembered.
          </div>
        </div>
        <Switch label="Agents may reveal" checked={access.agentsMayReveal} onCheckedChange={(on) => void setMayReveal(on)} />
      </div>
      <AlwaysAskRow entry={entry} on={access.alwaysAsk} hidden={false} />
      <HiddenFromAgentsRow entry={entry} />
      <div className="ee-agent-note">
        Agents use this Entry with <code>keefast-agent run</code>, or ask keefast to send it in an HTTP request, only to the
        hosts above. Shells, interpreters and programs that run others, such as bash, python, cargo or vim, are never remembered:
        they ask every time.
      </div>
    </div>
  );
}

/** The Always ask mark's row. While the Entry is Hidden from Agents (`hidden`), no pairing reaches
 * it, so the mark asks nothing: it says so rather than read as if it did. */
function AlwaysAskRow({ entry, on, hidden }: { entry: EntryDetail; on: boolean; hidden: boolean }) {
  const client = useQueryClient();
  const set = async (alwaysAsk: boolean) => {
    try {
      await api.setEntryAlwaysAsk(entry.vault, entry.id, alwaysAsk);
      await client.invalidateQueries({ queryKey: entryAgentAccessKey(entry) });
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  return (
    <div className="ee-agent-reveal">
      <div className="min-w-0">
        <div className="ee-agent-hosts-head">
          Always ask {hidden && <Badge tone="warn">Asks nothing while Hidden from Agents</Badge>}
        </div>
        <div className="ee-agent-note">
          {hidden
            ? "No pairing reaches this Entry while it is Hidden from Agents, so there is nothing to ask about. The mark is kept for when it isn't."
            : "Every use of this Entry by any Agent asks you, whatever an Agent access decision or a Standing approval allows, and your answer is never remembered. With no Approver to ask, the use is denied."}
        </div>
      </div>
      <Switch label="Always ask" checked={on} onCheckedChange={(next) => void set(next)} />
    </div>
  );
}

function pairingNames(access: EntryAgentAccess): string {
  const names = access.pairings.map((pairing) => pairing.name);
  if (names.length === 0) return "Agents";
  const last = names.pop()!;
  return names.length === 0 ? last : `${names.join(", ")} and ${last}`;
}

/** The hosts `http_request` may send the Entry's secrets to. A host that isn't one stays in the
 * field, with the reason in a toast. */
function AllowedHosts({ hosts, onChange }: { hosts: string[]; onChange: (hosts: string[]) => Promise<boolean> }) {
  const [host, setHost] = useState("");
  const add = async () => {
    if (!host.trim()) return;
    if (await onChange([...hosts, host.trim()])) setHost("");
  };
  return (
    <div className="ee-agent-hosts">
      <div className="ee-agent-hosts-head">Allowed hosts</div>
      {hosts.length === 0 ? (
        <div className="ee-empty">No host yet: HTTP requests can't send this Entry's secrets anywhere.</div>
      ) : (
        <div className="ee-agent-chips">
          {hosts.map((allowed) => (
            <span key={allowed} className="ee-agent-chip">
              <code>{allowed}</code>
              <button
                type="button"
                aria-label={`Remove ${allowed}`}
                onClick={() => void onChange(hosts.filter((other) => other !== allowed))}
              >
                <X />
              </button>
            </span>
          ))}
        </div>
      )}
      <div className="ee-agent-add">
        <Input
          aria-label="Allowed host"
          placeholder="api.github.com or *.example.com"
          value={host}
          onChange={(event) => setHost(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") void add();
          }}
        />
        <Button size="sm" variant="ghost" disabled={!host.trim()} onClick={() => void add()}>
          Add
        </Button>
      </div>
    </div>
  );
}

function AddDecision({
  access,
  kind,
  onCancel,
  onDecide,
}: {
  access: EntryAgentAccess;
  kind: AgentUseKind;
  onCancel: () => void;
  onDecide: (pairing: string, name: string, allow: boolean) => Promise<void>;
}) {
  const [first] = access.pairings;
  const [pairing, setPairing] = useState(first?.id ?? "");
  const [program, setProgram] = useState("");
  const decide = (allow: boolean) => {
    if (program.trim()) void onDecide(pairing, program.trim(), allow);
  };
  return (
    <div className="ee-agent-add">
      {access.pairings.length > 1 ? (
        <Select
          label="Agent"
          value={pairing}
          onValueChange={setPairing}
          options={access.pairings.map((candidate) => ({ value: candidate.id, label: candidate.name }))}
        />
      ) : (
        <span className="nm">{first?.name}</span>
      )}
      <span className="subtle">{kind === "host" ? "at" : "with"}</span>
      <Input
        aria-label={kind === "host" ? "Host" : "Program"}
        placeholder={kind === "host" ? "api.github.com" : "gh"}
        autoFocus
        value={program}
        onChange={(event) => setProgram(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") decide(true);
          if (event.key === "Escape") {
            event.stopPropagation();
            onCancel();
          }
        }}
      />
      <Button size="sm" disabled={!program.trim()} onClick={() => decide(true)}>
        Allow
      </Button>
      <Button variant="ghost" size="sm" disabled={!program.trim()} onClick={() => decide(false)}>
        Deny
      </Button>
      <Button variant="ghost" size="sm" onClick={onCancel}>
        Cancel
      </Button>
    </div>
  );
}
