// A pairing's Pairing scope (ADR 0016), as Vault settings → Agents shows and picks it: its own
// subgroup of the Agent group, and any Groups of the Vault the user gives it, up to the Whole
// Vault, the root Group. A Group inside one given, or inside its own subgroup, is in scope
// already, so it shows ticked and can't be picked on its own. The own subgroup counts only while
// it is in the Agent group. The Recycle Bin is never listed. A Group Hidden from Agents, marked
// or below one that is, is listed but never shown as reached, and says so: one the scope holds
// shows ticked, so it can be taken out, and any other unticked, and can't be picked.

import type { AgentSettingsView, GroupId, ScopeGroup } from "@/bindings";
import { Check } from "@/kit";

import { hiddenGroups } from "./hidden";

/** What picking a scope reads of a Vault's Agent settings: its Groups, its Agent group and the
 * Groups marked Hidden from Agents. An Agent host's pairing request carries just these. */
export type ScopeSettings = Pick<AgentSettingsView, "groups" | "agentGroup" | "hiddenGroups">;

/** How a Group stands in a scope being picked. `hiddenGiven` is a Group Hidden from Agents
 * that the scope holds, which reaches nothing while it is; `hidden`, any other one. */
export type ScopeMark = "own" | "given" | "inside" | "out" | "hidden" | "hiddenGiven";

/** The root Group: the Whole Vault. */
export function rootGroup(settings: ScopeSettings): ScopeGroup | undefined {
  return settings.groups.find((group) => group.depth === 0);
}

/** Whether `scope` is the Whole Vault. */
export function isWholeVault(settings: ScopeSettings, scope: GroupId[]): boolean {
  const root = rootGroup(settings);
  return root !== undefined && scope.includes(root.id);
}

/** `scope` with the Whole Vault ticked or unticked. The Groups chosen before stay beside the
 * root Group, so unticking it gives them back. */
export function setWholeVault(settings: ScopeSettings, scope: GroupId[], on: boolean): GroupId[] {
  const root = rootGroup(settings);
  if (!root) return scope;
  const chosen = scope.filter((id) => id !== root.id);
  return on ? [...chosen, root.id] : chosen;
}

/** Whether `group` is below the Agent group, at any depth. */
function inAgentGroup(settings: ScopeSettings, group: GroupId): boolean {
  const at = settings.groups.findIndex((candidate) => candidate.id === settings.agentGroup);
  const agents = settings.groups[at];
  if (!agents) return false;
  for (const below of settings.groups.slice(at + 1)) {
    if (below.depth <= agents.depth) return false;
    if (below.id === group) return true;
  }
  return false;
}

/** The own subgroup `own`, if it still counts as the pairing's own: only while it is in the
 * Agent group, as the scope walk counts it. Moved out, it is just another Group. */
function ownWhileInAgentGroup(settings: ScopeSettings, own: GroupId | null): GroupId | null {
  return own !== null && inAgentGroup(settings, own) ? own : null;
}

/** Each Group's mark for a pairing whose own subgroup is `own` and which was given `scope`. */
export function scopeMarks(settings: ScopeSettings, ownGroup: GroupId | null, scope: GroupId[]): Map<GroupId, ScopeMark> {
  const own = ownWhileInAgentGroup(settings, ownGroup);
  const hidden = hiddenGroups(settings);
  const marks = new Map<GroupId, ScopeMark>();
  // The Groups above the one being looked at, by depth, and whether any of them is in scope.
  const covered: boolean[] = [];
  for (const group of settings.groups) {
    const above = covered.slice(0, group.depth).some(Boolean);
    const mark: ScopeMark = hidden.has(group.id)
      ? scope.includes(group.id)
        ? "hiddenGiven"
        : "hidden"
      : group.id === own
        ? "own"
        : scope.includes(group.id)
          ? "given"
          : above
            ? "inside"
            : "out";
    marks.set(group.id, mark);
    covered[group.depth] = mark !== "out" && mark !== "hidden" && mark !== "hiddenGiven";
    covered.length = group.depth + 1;
  }
  return marks;
}

/** `scope` with `group` given or taken back; giving a Group drops the Groups inside it, which
 * it covers. */
export function toggleGroup(settings: ScopeSettings, scope: GroupId[], group: GroupId, give: boolean): GroupId[] {
  if (!give) return scope.filter((id) => id !== group);
  const at = settings.groups.findIndex((candidate) => candidate.id === group);
  const given = settings.groups[at];
  const inside = new Set<GroupId>();
  if (given) {
    const depth = given.depth;
    for (const below of settings.groups.slice(at + 1)) {
      if (below.depth <= depth) break;
      inside.add(below.id);
    }
  }
  return [...scope.filter((id) => !inside.has(id)), group];
}

/** The Groups a pairing reaches, as its row says: its own subgroup's path first, then those it
 * was given, or the Whole Vault. A Group Hidden from Agents isn't named: the pairing doesn't
 * reach it. */
export function scopeSummary(settings: ScopeSettings, ownGroup: GroupId | null, scope: GroupId[]): string {
  const hidden = hiddenGroups(settings);
  const root = rootGroup(settings);
  if (isWholeVault(settings, scope) && !(root && hidden.has(root.id))) return "Reaches the Whole Vault";
  const own = ownWhileInAgentGroup(settings, ownGroup);
  const path = (id: GroupId) => (hidden.has(id) ? undefined : settings.groups.find((group) => group.id === id)?.path);
  const paths = [...(own === null ? [] : [own]), ...scope.filter((id) => id !== own)].map(path).filter((p): p is string => p !== undefined);
  return paths.length > 0 ? `Reaches ${paths.join(", ")}` : "Reaches nothing";
}

/** Picks a pairing's scope: the Whole Vault, or Groups from the Vault's tree. */
export function ScopePicker({
  settings,
  own,
  scope,
  onChange,
}: {
  settings: ScopeSettings;
  /** Its own subgroup, if it has one yet. */
  own: GroupId | null;
  scope: GroupId[];
  onChange: (scope: GroupId[]) => void;
}) {
  const root = rootGroup(settings);
  const whole = isWholeVault(settings, scope);
  const marks = scopeMarks(settings, own, scope);
  const hidden = hiddenGroups(settings);
  const groups = settings.groups.filter((group) => group.depth > 0);
  return (
    <div className="flex flex-col gap-2">
      {root && (
        <div className="flex flex-col gap-1">
          <Check checked={whole} onCheckedChange={(on) => onChange(setWholeVault(settings, scope, on))}>
            Whole Vault
          </Check>
          <div className="hint">
            Every Group and Entry, never the Recycle Bin{hidden.size > 0 ? " or what is Hidden from Agents" : ""}.
          </div>
        </div>
      )}
      {groups.length === 0 ? (
        <div className="hint">The Vault has no Groups to choose.</div>
      ) : (
        <div className="scope-groups flex max-h-[220px] flex-col gap-2 overflow-y-auto" role="group" aria-label="Groups">
          {groups.map((group) => {
            const marked = marks.get(group.id) ?? "out";
            const mark = whole && marked !== "hidden" && marked !== "hiddenGiven" ? "inside" : marked;
            const isHidden = mark === "hidden" || mark === "hiddenGiven";
            return (
              <div key={group.id} className="min-w-0" style={{ paddingLeft: (group.depth - 1) * 18 }}>
                <Check
                  className="min-w-0"
                  checked={mark !== "out" && mark !== "hidden"}
                  disabled={mark === "own" || mark === "inside" || mark === "hidden"}
                  onCheckedChange={(on) => onChange(toggleGroup(settings, scope, group.id, on))}
                >
                  <span className="truncate">{group.name}</span>
                  {mark === "own" && <span className="hint flex-none">· its own subgroup</span>}
                  {isHidden && <span className="hint flex-none">· Hidden from Agents</span>}
                </Check>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
