// What Vault settings → Agents shows of an Agent pairing's Standing approvals (ADR 0016): the
// Groups it may use unattended, each with its end date and its shells box, and the Groups a new
// one can go on: those the pairing reaches. A Group Hidden from Agents, or one below it, is
// reached by no pairing: no new approval goes on it, and one already there allows nothing while
// it is, as the scope picker shows such a Group never reached.
//
// An end date is a day the user picks. The approval allows through the end of that day in this
// computer's time zone: it is stored as the instant the next day starts here, which every host
// compares with its own clock, whatever its time zone. An approval changed without picking
// another day keeps the instant it has, and one set in another time zone shows that instant.

import type { AgentPairingView, AgentSettingsView, GroupId, ScopeGroup, StandingApprovalView } from "@/bindings";

import { hiddenGroups } from "./hidden";
import { isWholeVault, scopeMarks } from "./PairingScope";

/** No Group Hidden from Agents. */
const NONE_HIDDEN: ReadonlySet<GroupId> = new Set();

/** The Groups a Standing approval can go on for `pairing`: those it reaches, in tree order. */
export function approvableGroups(settings: AgentSettingsView, pairing: AgentPairingView): ScopeGroup[] {
  // A pairing that needs a new subgroup reaches nothing in the Group it was made with, nor below
  // it (#270): out of its reach as a Group Hidden from Agents is out of every pairing's.
  const left = pairing.needsNewSubgroup !== null;
  const out = new Set([...hiddenGroups(settings), ...(left ? hiddenGroups({ groups: settings.groups, hiddenGroups: [pairing.group] }) : [])]);
  if (isWholeVault(settings, pairing.scope)) return settings.groups.filter((group) => !out.has(group.id));
  const marks = scopeMarks(settings, left ? null : pairing.group, pairing.scope);
  return settings.groups.filter((group) => !out.has(group.id) && (marks.get(group.id) ?? "out") !== "out");
}

/** A Group as an approval names it: its path from the root, the Whole Vault for the root. */
export function groupLabel(path: string | null): string {
  if (path === null) return "A Group no longer in the Vault";
  return path === "" ? "Whole Vault" : path;
}

const pad = (n: number) => String(n).padStart(2, "0");

/** `YYYY-MM-DD` of `date`, here. */
function localDay(date: Date): string {
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

/** Whether `text` is a real day written `YYYY-MM-DD`. */
export function validDay(text: string): boolean {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(text);
  if (!match) return false;
  const [, year, month, day] = match.map(Number) as [number, number, number, number];
  const date = new Date(year, month - 1, day);
  return date.getFullYear() === year && date.getMonth() === month - 1 && date.getDate() === day;
}

/** The end of the day `day` (`YYYY-MM-DD`) here, in seconds since 1970 UTC: the instant the
 * next day starts, from which the approval no longer allows. */
export function endOfDay(day: string): number {
  const [year, month, date] = day.split("-").map(Number) as [number, number, number];
  return Math.floor(new Date(year, month - 1, date + 1).getTime() / 1000);
}

/** The last day, here, an approval ending at `endsAt` allows: the day before the one that
 * instant starts, or its own day if it falls within it. */
export function lastDay(endsAt: number): string {
  return localDay(new Date((endsAt - 1) * 1000));
}

/** `YYYY-MM-DD` here `days` days after `from` (seconds). */
export function dayIn(days: number, from = Date.now() / 1000): string {
  const date = new Date(from * 1000);
  return localDay(new Date(date.getFullYear(), date.getMonth(), date.getDate() + days));
}

/** The latest end the app can give an approval, in seconds since 1970 UTC: early on 2106-02-07. */
export const LATEST_END = 4_294_967_295;

/** Whether `seconds` is the instant a day starts here. */
export function startsADay(seconds: number): boolean {
  const date = new Date(seconds * 1000);
  return date.getHours() === 0 && date.getMinutes() === 0 && date.getSeconds() === 0;
}

type Shown = Pick<StandingApprovalView, "endsAt" | "ended" | "readable">;

/** Whether an approval has ended at `now` (seconds): it had when read, or its end has passed since. */
export function hasEnded(approval: Shown, now: number): boolean {
  return approval.ended || (approval.endsAt !== null && approval.endsAt <= now);
}

/** How long an approval lasts, as its line says it: through a day, when it ends as a day starts
 * here, or until the moment it ends, as one set in another time zone does. */
export function endText(approval: Shown, now = Date.now() / 1000): string {
  if (!approval.readable) return "This version of keefast can't read it, so it allows nothing";
  if (approval.endsAt === null) return "No end date";
  const ended = hasEnded(approval, now);
  if (startsADay(approval.endsAt)) {
    const day = new Date((approval.endsAt - 1) * 1000).toLocaleDateString(undefined, { dateStyle: "medium" });
    return ended ? `Ended after ${day}` : `Until the end of ${day}`;
  }
  const moment = new Date(approval.endsAt * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  return ended ? `Ended ${moment}` : `Until ${moment}`;
}

/** Whether an approval still lets the pairing work unattended at `now`: never on a Group in
 * `hidden`, Hidden from Agents. */
export function inForce(approval: StandingApprovalView, now = Date.now() / 1000, hidden = NONE_HIDDEN): boolean {
  return approval.readable && approval.inScope && !hidden.has(approval.group) && !hasEnded(approval, now);
}

/** Whether an approval allows nothing, yet still answers for its Group, ended or unreadable: its
 * Entries ask, whatever an approval on a Group above allows. Not one on a Group in `hidden`,
 * whose Entries no pairing reaches at all. */
export function holdsBack(approval: StandingApprovalView, now = Date.now() / 1000, hidden = NONE_HIDDEN): boolean {
  return approval.inScope && !hidden.has(approval.group) && !inForce(approval, now, hidden);
}

/** Whether the Group at `path` is inside the one at `above`. */
function inside(path: string, above: string): boolean {
  return above === "" ? path !== "" : path.startsWith(`${above}/`);
}

/** What a pairing's row says of its Standing approvals at `now`, or null when none is in force:
 * the Groups it works unattended in, and those inside them that ask all the same. */
export function unattendedText(approvals: readonly StandingApprovalView[], now = Date.now() / 1000, hidden = NONE_HIDDEN): string | null {
  const live = approvals.filter((approval) => inForce(approval, now, hidden));
  if (live.length === 0) return null;
  const names = (some: readonly StandingApprovalView[]) => some.map((approval) => groupLabel(approval.path)).join(", ");
  const except = approvals.filter(
    (approval) =>
      holdsBack(approval, now, hidden) && approval.path !== null && live.some((above) => above.path !== null && inside(approval.path!, above.path)),
  );
  return `Works unattended in ${names(live)}${except.length > 0 ? `, except ${names(except)}` : ""}`;
}

/** An approval being added or changed. */
export interface Draft {
  group: GroupId;
  /** Whether it was there already: its Group can't change. */
  existing: boolean;
  ends: boolean;
  /** `YYYY-MM-DD`, the last day it allows. */
  day: string;
  shells: boolean;
  /** The end it has, kept unless the user picks another day. */
  endsAt: number | null;
}

/** A new approval on `group`: no end date, the shells box unticked. */
export function newDraft(group: GroupId): Draft {
  return { group, existing: false, ends: false, day: dayIn(30), shells: false, endsAt: null };
}

/** `approval`, to be changed. */
export function editDraft(approval: StandingApprovalView): Draft {
  return {
    group: approval.group,
    existing: true,
    ends: approval.endsAt !== null,
    day: approval.endsAt === null ? dayIn(30) : lastDay(approval.endsAt),
    shells: approval.shells,
    endsAt: approval.endsAt,
  };
}

/** Whether `draft` keeps the end it has: the user picked no other day. */
export function keepsEnd(draft: Draft): boolean {
  return draft.ends && draft.endsAt !== null && draft.day === lastDay(draft.endsAt);
}

/** The end `draft` saves, in seconds since 1970 UTC, or null for no end date. */
export function draftEnd(draft: Draft): number | null {
  if (!draft.ends) return null;
  return keepsEnd(draft) ? draft.endsAt : endOfDay(draft.day);
}

/** Why `draft` can't be saved, or null. */
export function draftError(draft: Draft, now = Date.now() / 1000): string | null {
  if (!draft.ends || keepsEnd(draft)) return null;
  if (!validDay(draft.day)) return "Write the last day it allows as YYYY-MM-DD.";
  const end = endOfDay(draft.day);
  if (end <= now) return "Choose today or a later day.";
  if (end > LATEST_END) return "Choose a last day no later than 2106-02-05.";
  return null;
}
