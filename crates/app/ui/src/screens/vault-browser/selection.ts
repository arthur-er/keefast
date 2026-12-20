// Selecting several Entries in the Entry list, to move, tag, colour, restore or delete them at
// once: Ctrl (Cmd) + click adds or takes away one, Shift + click takes the run from the selected
// Entry, Ctrl A takes every Entry shown. A plain click selects one again. The marks are the
// list's own; the backend's selection (`View.entry`) stays the one Entry the detail shows.
// Dragging a marked row carries every marked Entry (lib/drag.ts).

import type { EntryKey } from "@/bindings";

import { entryKey } from "./grouping";

/** An Entry in the list as `entryKey` keys it. */
type Listed = { vault: number; id: string };

/** The marks after Ctrl + click on `entry`: it is added, or taken away when it was marked. With
 * nothing marked yet, the Entry the detail shows is marked too, so the click adds to it. */
export function toggleMark(marked: ReadonlySet<string>, entry: Listed, selected: EntryKey | null): Set<string> {
  const next = new Set(marked);
  if (next.size === 0 && selected) next.add(`${selected.vault}:${selected.entry}`);
  const key = entryKey(entry);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  return next;
}

/** The marks after Shift + click on `entry`: the Entries shown from the selected one to it,
 * either way, or just it when the selected one isn't shown. */
export function markRange(shown: readonly Listed[], selected: EntryKey | null, entry: Listed): Set<string> {
  const to = shown.findIndex((item) => entryKey(item) === entryKey(entry));
  const from = selected ? shown.findIndex((item) => item.vault === selected.vault && item.id === selected.entry) : -1;
  if (to < 0) return new Set();
  if (from < 0) return new Set([entryKey(entry)]);
  const [start, end] = from <= to ? [from, to] : [to, from];
  return new Set(shown.slice(start, end + 1).map(entryKey));
}
