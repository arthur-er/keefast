// Hidden from Agents (ADR 0016), as the Groups of Vault settings → Agents give it: a Group
// marked so is out of every pairing's reach, and so is every Group below it, whatever a
// Pairing scope says.

import type { AgentSettingsView, GroupId } from "@/bindings";

/** The Groups Hidden from Agents: each one marked, and every Group below one. */
export function hiddenGroups(settings: Pick<AgentSettingsView, "groups" | "hiddenGroups">): Set<GroupId> {
  const marked = new Set(settings.hiddenGroups);
  const hidden = new Set<GroupId>();
  // Whether each Group above the one being looked at, by depth, is hidden.
  const above: boolean[] = [];
  for (const group of settings.groups) {
    const isHidden = marked.has(group.id) || above.slice(0, group.depth).some(Boolean);
    if (isHidden) hidden.add(group.id);
    above[group.depth] = isHidden;
    above.length = group.depth + 1;
  }
  return hidden;
}

/** How `group` stands: marked itself, hidden by a Group above it that is, or neither. */
export function groupHiddenFromAgents(
  settings: Pick<AgentSettingsView, "groups" | "hiddenGroups">,
  group: GroupId,
): "marked" | "byGroup" | "no" {
  if (settings.hiddenGroups.includes(group)) return "marked";
  return hiddenGroups(settings).has(group) ? "byGroup" : "no";
}

/** Whether Agents are in use in the Vault: it has an Agent group, an Agent pairing or a Gateway
 * pairing. Only then does the app offer the Hidden from Agents mark. */
export function agentsInUse(settings: Pick<AgentSettingsView, "agentGroup" | "pairings" | "gateways">): boolean {
  return settings.agentGroup !== null || settings.pairings.length > 0 || settings.gateways.length > 0;
}

/** Whether a Group's right-click menu offers Hidden from Agents: where Agents are in use, and on
 * a Group hidden already wherever, so the mark can be cleared. */
export function showsGroupHiddenItem(
  settings: Pick<AgentSettingsView, "agentGroup" | "pairings" | "gateways" | "groups" | "hiddenGroups">,
  group: GroupId,
): boolean {
  return agentsInUse(settings) || groupHiddenFromAgents(settings, group) !== "no";
}
