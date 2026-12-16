// An Agent pairing's Standing approvals (ADR 0016), from its row in Vault settings → Agents:
// the Groups whose Entries its `run` and `http_request` use without asking, so its agents work
// unattended, each with an end date and the "also shells and interpreters" box, unticked unless
// the user ticks it. Added, changed and removed here; a removal holds from the next request.

import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { CalendarDays, Plus } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { AgentPairingView, AgentSettingsView, GroupId, StandingApprovalView, VaultId } from "@/bindings";
import { Badge, Button, Check, Dialog, Field, Select, toast } from "@/kit";

import {
  approvableGroups, dayIn, endOfDay, endText, groupLabel, lastDay, unattendedText, validDay,
} from "./standingApprovals";

export const SHELLS_LABEL = "also shells and interpreters";
const SHELLS_NOTE = "bash, python, node and the like can do anything with a secret. Unticked, they still ask you every time.";
const DIALOG_NOTE =
  "Its run and http_request use the Entries in these Groups, and in their subgroups, without asking you, so its agents work unattended, on every host serving this Vault. A reveal always asks.";
const END_NOTE = "It allows through the end of that day, in this computer's time zone.";

export const standingApprovalsKey = (vault: VaultId, pairing: string) => ["standingApprovals", vault, pairing] as const;

/** A pairing's Standing approvals, refetched when the Vault changes. */
export function useStandingApprovals(vault: VaultId, pairing: string) {
  return useQuery({ queryKey: standingApprovalsKey(vault, pairing), queryFn: () => api.getStandingApprovals(vault, pairing) });
}

/** What the pairing's row says of its Standing approvals, if any is in force. */
export function UnattendedLine({ vault, pairing }: { vault: VaultId; pairing: string }) {
  const approvals = useStandingApprovals(vault, pairing);
  const text = unattendedText(approvals.data ?? []);
  return text ? <div className="desc pair-meta truncate">{text}</div> : null;
}

/** An approval being added or changed. */
interface Draft {
  group: GroupId;
  /** Whether it was there already: its Group can't change. */
  existing: boolean;
  ends: boolean;
  /** `YYYY-MM-DD`, the last day it allows. */
  day: string;
  shells: boolean;
}

/** Why `draft` can't be saved, or null. */
export function draftError(draft: Draft, now = Date.now() / 1000): string | null {
  if (!draft.ends) return null;
  if (!validDay(draft.day)) return "Write the last day it allows as YYYY-MM-DD.";
  if (endOfDay(draft.day) <= now) return "Choose today or a later day.";
  return null;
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
  const free = approvableGroups(settings, pairing).filter((group) => !given.some((approval) => approval.group === group.id));
  const refresh = () => client.invalidateQueries({ queryKey: standingApprovalsKey(vault, pairing.id) });

  const startAdding = () => {
    const first = free[0];
    if (!first) return;
    setError(null);
    setDraft({ group: first.id, existing: false, ends: false, day: dayIn(30), shells: false });
  };
  const startEditing = (approval: StandingApprovalView) => {
    setError(null);
    setDraft({
      group: approval.group,
      existing: true,
      ends: approval.endsAt !== null,
      day: approval.endsAt === null ? dayIn(30) : lastDay(approval.endsAt),
      shells: approval.shells,
    });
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
      await api.setStandingApproval(vault, pairing.id, draft.group, draft.ends ? endOfDay(draft.day) : null, draft.shells);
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
                    <div className="lbl truncate">{groupLabel(approval.path)}</div>
                    <div className="desc pair-meta flex flex-wrap items-center gap-1.5">
                      <span>{endText(approval)}</span>
                      {approval.shells && <Badge tone="warn">{SHELLS_LABEL}</Badge>}
                      {!approval.inScope && <Badge tone="danger">Not in its scope: allows nothing</Badge>}
                    </div>
                  </div>
                  <div className="ctl">
                    <Button size="sm" variant="ghost" aria-label={`Change the Standing approval on ${groupLabel(approval.path)}`} onClick={() => startEditing(approval)}>
                      Change…
                    </Button>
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
            {error ? <div className="error-msg">{error}</div> : <div className="hint">{END_NOTE}</div>}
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
