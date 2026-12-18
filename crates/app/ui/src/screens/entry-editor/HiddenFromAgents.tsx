// Hidden from Agents (ADR 0016) in Entry editor A's Agents section: a mark that keeps this Entry
// out of every Agent and Gateway pairing's reach, whatever its Pairing scope says, including
// pairings connected later. An Entry in a Group marked so is hidden whatever its own mark says.
// Kept in the Vault, not in the Entry, so it applies at once and makes no Entry history.

import type { ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";

import { api, errorMessage } from "@/api";
import type { EntryDetail, EntryHiddenFromAgents } from "@/bindings";
import { Switch, toast } from "@/kit";

export const entryHiddenFromAgentsKey = (entry: EntryDetail) => ["entryHiddenFromAgents", entry.vault, entry.id] as const;

/** Whether `entry` is Hidden from Agents; `undefined` until known, or for a new Entry. */
export function useEntryHiddenFromAgents(entry: EntryDetail | null) {
  return useQuery({
    queryKey: entry ? entryHiddenFromAgentsKey(entry) : ["entryHiddenFromAgents", "new"],
    queryFn: () => api.getEntryHiddenFromAgents(entry!.vault, entry!.id),
    enabled: entry !== null,
  });
}

/** Whether no pairing reaches the Entry: marked itself, or in a Group that is. */
export function isHiddenFromAgents(hidden: EntryHiddenFromAgents | undefined): boolean {
  return !!hidden && (hidden.marked || hidden.byGroup);
}

/** The mark's row: its switch shows and sets the Entry's own mark. */
export function HiddenFromAgentsRow({ entry }: { entry: EntryDetail }) {
  const hidden = useEntryHiddenFromAgents(entry);
  if (!hidden.data) return null;
  const { marked, byGroup } = hidden.data;
  const set = async (on: boolean) => {
    try {
      await api.setEntryHiddenFromAgents(entry.vault, entry.id, on);
      await hidden.refetch();
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  return (
    <div className="ee-agent-reveal">
      <div className="min-w-0">
        <div className="ee-agent-hosts-head">Hidden from Agents</div>
        <div className="ee-agent-note">
          {byGroup
            ? "Its Group is Hidden from Agents, so this Entry is too, whatever its own mark says."
            : "Keeps this Entry out of every Agent and Gateway pairing's reach, whatever its scope says, pairings connected later included. To them, it doesn't exist."}
        </div>
      </div>
      <Switch label="Hidden from Agents" checked={marked} onCheckedChange={(on) => void set(on)} />
    </div>
  );
}

/** The Agents section of an Entry Hidden from Agents, or of one no pairing reaches yet: nothing
 * else in it applies. `children` are the other marks that do, shown above this one. */
export function HiddenFromAgentsSection({ entry, children }: { entry: EntryDetail; children?: ReactNode }) {
  return (
    <div className="ee-sec">
      <div className="ee-sec-head">
        <h3>Agents</h3>
      </div>
      {children}
      <HiddenFromAgentsRow entry={entry} />
    </div>
  );
}
