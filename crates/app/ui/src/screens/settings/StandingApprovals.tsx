// An Agent pairing's Standing approvals (ADR 0016), from its row in Vault settings → Agents:
// the Groups whose Entries its `run` and `http_request` use without asking, so its agents work
// unattended, each with an end date and the "also shells and interpreters" box, unticked unless
// the user ticks it. Added, changed and removed here; a removal holds from the next request. One
// on a Group Hidden from Agents is labelled as the scope picker labels that Group, allows nothing
// while it is, and can only be removed (a coordinator decision of 2026-12-18 where #218 and #219
// meet).

import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CalendarDays, Plus } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { AgentPairingView, AgentSettingsView, GroupId, StandingApprovalView, VaultId } from "@/bindings";
import { Badge, Button, Check, Dialog, Field, Select, toast } from "@/kit";

import { hiddenGroups } from "./hidden";
import {
  type Draft, approvableGroups, dayIn, draftEnd, draftError, editDraft, endText, groupLabel, holdsBack, keepsEnd, newDraft, startsADay,
  unattendedText,
} from "./standingApprovals";

export const SHELLS_LABEL = "also shells and interpreters";
const SHELLS_NOTE =
  "bash, python, node and the like can do anything with a secret. With this unticked, a program keefast knows as a shell or an interpreter still asks you every time.";
const HELD_BACK_NOTE = "Its Group's Entries ask, whatever a Standing approval on a Group above allows.";
const DIALOG_NOTE =
  "Its run and http_request use the Entries in these Groups, and in their subgroups, without asking you, so its agents work unattended, on every host serving this Vault. A reveal always asks.";
const END_NOTE = "It allows through the end of that day, in this computer's time zone.";

export const standingApprovalsKey = (vault: VaultId, pairing: string) => ["standingApprovals", vault, pairing] as const;

/** A pairing's Standing approvals, refetched when the Vault changes. */
export function useStandingApprovals(vault: VaultId, pairing: string) {
  return useQuery({ queryKey: standingApprovalsKey(vault, pairing), queryFn: () => api.getStandingApprovals(vault, pairing) });
}

/** The time now, in seconds since 1970 UTC, taken again as the next of `approvals`' ends
 * passes, so what is shown of them stays true without the Vault changing. */
function useNow(approvals: readonly StandingApprovalView[]): number {
  const [now, setNow] = useState(() => Date.now() / 1000);
  const next = Math.min(...approvals.map((approval) => approval.endsAt ?? Infinity).filter((end) => end > now));
  useEffect(() => {
    if (!Number.isFinite(next)) return;
    const timer = setTimeout(() => setNow(Date.now() / 1000), Math.min(Math.max(0, (next - Date.now() / 1000) * 1000), 2_147_483_647));
    return () => clearTimeout(timer);
  }, [next, now]);
  return now;
}

/** What the pairing's row says of its Standing approvals, if any is in force. One on a Group in
 * `hidden`, Hidden from Agents, isn't. */
export function UnattendedLine({ vault, pairing, hidden }: { vault: VaultId; pairing: string; hidden?: ReadonlySet<GroupId> }) {
  const approvals = useStandingApprovals(vault, pairing);
  const given = approvals.data ?? [];
  const now = useNow(given);
  const text = unattendedText(given, now, hidden);
  return text ? <div className="desc pair-meta truncate">{text}</div> : null;
}

export function StandingApprovalsDialog({
  vault,
  settings,
  pairing,
  onClose,
}: {
  vault: VaultId;
  settings: AgentSettingsView;
  pairing: AgentPairingView;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const approvals = useStandingApprovals(vault, pairing.id);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const given = approvals.data ?? [];
  const now = useNow(given);
  const hidden = hiddenGroups(settings);
  const free = approvableGroups(settings, pairing).filter((group) => !given.some((approval) => approval.group === group.id));
  const refresh = () => client.invalidateQueries({ queryKey: standingApprovalsKey(vault, pairing.id) });

  const startAdding = () => {
    const first = free[0];
    if (!first) return;
    setError(null);
    setDraft(newDraft(first.id));
  };
  const startEditing = (approval: StandingApprovalView) => {
    setError(null);
    setDraft(editDraft(approval));
  };
  const save = async () => {
    if (!draft) return;
    const problem = draftError(draft);
    if (problem) {
      setError(problem);
      return;
    }
    setBusy(true);
    try {
      await api.setStandingApproval(vault, pairing.id, draft.group, draftEnd(draft), draft.shells);
      setDraft(null);
      await refresh();
    } catch (caught) {
      setError(errorMessage(caught));
    } finally {
      setBusy(false);
    }
  };
  const remove = (approval: StandingApprovalView) =>
    api.removeStandingApproval(vault, pairing.id, approval.group).then(
      () => {
        toast(`Standing approval on ${groupLabel(approval.path)} removed`, { icon: "check" });
        return refresh();
      },
      (caught: unknown) => toast(errorMessage(caught), { icon: "error" }),
    );

  return (
    <Dialog
      open
      onOpenChange={(next) => next || onClose()}
      className="standing-approvals"
      title={<>Standing approvals for “{pairing.name}”</>}
      description={DIALOG_NOTE}
      footer={
        draft ? (
          <>
            <Button variant="ghost" onClick={() => setDraft(null)}>
              Cancel
            </Button>
            <Button variant="primary" disabled={busy} onClick={() => void save()}>
              {draft.existing ? "Save" : "Add"}
            </Button>
          </>
        ) : (
          <Button variant="primary" onClick={onClose}>
            Done
          </Button>
        )
      }
    >
      {draft ? (
        <DraftForm settings={settings} pairing={pairing} draft={draft} free={free.map((group) => group.id)} error={error} onChange={(next) => setDraft({ ...draft, ...next })} />
      ) : (
        <div className="flex flex-col gap-3">
          {approvals.isError ? (
            <div className="hint" role="alert">
              {errorMessage(approvals.error)}
            </div>
          ) : approvals.isPending ? (
            <div className="hint">Reading its Standing approvals…</div>
          ) : given.length === 0 ? (
            <div className="hint">No Standing approval: each use follows its Agent access decisions and the Vault's Default agent policy.</div>
          ) : (
            <ul className="flex flex-col gap-2" aria-label="Standing approvals">
              {given.map((approval) => (
                <li key={approval.group} className="set-row pair">
                  <div className="txt">
                    <div className="lbl truncate">
                      {groupLabel(approval.path)}
                      {hidden.has(approval.group) && <span className="hint"> · Hidden from Agents</span>}
                    </div>
                    <div className="desc pair-meta flex flex-wrap items-center gap-1.5">
                      <span>{endText(approval, now)}</span>
                      {approval.shells && <Badge tone="warn">{SHELLS_LABEL}</Badge>}
                      {!approval.inScope && <Badge tone="danger">Not in its scope: allows nothing</Badge>}
                      {hidden.has(approval.group) && <Badge tone="warn">Allows nothing while it is</Badge>}
                    </div>
                    {holdsBack(approval, now, hidden) && <div className="desc pair-meta">{HELD_BACK_NOTE}</div>}
                  </div>
                  <div className="ctl">
                    {approval.readable && !hidden.has(approval.group) && (
                      <Button size="sm" variant="ghost" aria-label={`Change the Standing approval on ${groupLabel(approval.path)}`} onClick={() => startEditing(approval)}>
                        Change…
                      </Button>
                    )}
                    <Button size="sm" aria-label={`Remove the Standing approval on ${groupLabel(approval.path)}`} onClick={() => void remove(approval)}>
                      Remove
                    </Button>
                  </div>
                </li>
              ))}
            </ul>
          )}
          <div>
            <Button size="sm" disabled={free.length === 0 || approvals.isPending} onClick={startAdding}>
              <Plus /> Add a Standing approval…
            </Button>
          </div>
        </div>
      )}
    </Dialog>
  );
}

/** What the form says of the end: through the day picked, or, for one set in another time zone and
 * kept, the moment it ends. */
function endNote(draft: Draft): string {
  if (!keepsEnd(draft) || draft.endsAt === null || startsADay(draft.endsAt)) return END_NOTE;
  const moment = new Date(draft.endsAt * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  return `It ends ${moment} here, as it was set elsewhere. Pick another day to have it allow through the end of that day, in this computer's time zone.`;
}

function DraftForm({
  settings,
  pairing,
  draft,
  free,
  error,
  onChange,
}: {
  settings: AgentSettingsView;
  pairing: AgentPairingView;
  draft: Draft;
  free: GroupId[];
  error: string | null;
  onChange: (change: Partial<Draft>) => void;
}) {
  const groups = approvableGroups(settings, pairing);
  const options = groups.filter((group) => draft.existing || free.includes(group.id)).map((group) => ({ value: group.id, label: groupLabel(group.path) }));
  const current = groups.find((group) => group.id === draft.group);
  return (
    <form
      className="flex flex-col gap-3"
      onSubmit={(event) => event.preventDefault()}
    >
      <Field label="Group" hint="Its subgroups are covered too. A Standing approval on a subgroup takes the place of this one there.">
        {draft.existing ? (
          <div className="lbl">{groupLabel(current?.path ?? null)}</div>
        ) : (
          <Select label="Group" value={draft.group} options={options} onValueChange={(group) => onChange({ group })} />
        )}
      </Field>
      <div className="flex flex-col gap-1">
        <Check checked={draft.ends} onCheckedChange={(ends) => onChange({ ends })}>
          Ends after a day I choose
        </Check>
        {draft.ends ? (
          <>
            <label className={`input mono ${error ? "invalid" : ""}`}>
              <CalendarDays className="ico-sm" />
              <input value={draft.day} placeholder="YYYY-MM-DD" aria-label="Last day" spellCheck={false} onChange={(event) => onChange({ day: event.target.value })} />
            </label>
            <div className="hstack mt-0.5 gap-1">
              {(
                [
                  ["Today", 0],
                  ["A week", 6],
                  ["30 days", 29],
                ] as const
              ).map(([label, days]) => (
                <button key={days} type="button" className="btn secondary sm" onClick={() => onChange({ day: dayIn(days) })}>
                  {label}
                </button>
              ))}
            </div>
            {error ? <div className="error-msg">{error}</div> : <div className="hint">{endNote(draft)}</div>}
          </>
        ) : (
          <>
            <div className="hint">No end date: it lasts until you remove it.</div>
            {error && <div className="error-msg">{error}</div>}
          </>
        )}
      </div>
      <div className="flex flex-col gap-1">
        <Check checked={draft.shells} onCheckedChange={(shells) => onChange({ shells })}>
          {SHELLS_LABEL}
        </Check>
        <div className="hint">{SHELLS_NOTE}</div>
      </div>
    </form>
  );
}
