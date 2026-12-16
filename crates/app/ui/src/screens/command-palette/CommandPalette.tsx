// Command palette A: classic centred, grouped sections (DESIGN.md §7). Ctrl K opens it (Ctrl
// Shift P too). With nothing typed it lists every command the screens on display registered
// (`useAppCommand`), grouped by section, with their keys; typing ranks commands and Entries
// together with keefast's fuzzy matching. Enter on an Entry opens a page of its actions (copy,
// open, go to it, edit, history, move, delete…, and its Plugins' commands, such as "Copy card
// number"); "Move to Group…" opens a page of its Vault's Groups (palette C's move page). Ctrl C /
// B / T on a highlighted Entry copy at once (or the keys the user gave them), and a Plugin
// command's keys on its page; Ctrl or Shift + Enter goes straight to the Entry in the list.
//
// Typing also finds the places to go to (Vaults, Groups, Smart lists, Recycle Bins, tags, colours),
// and "Go to…" lists them all. With nothing typed, what the palette ran lately this session comes
// first (kept in memory only), and the keys-only moves through the list (Up, Down, First, Last)
// are left out.
//
// A screen's commands show here by registering them with `useAppCommand`; nothing here needs
// to change. Sections the palette doesn't know yet are listed by name before "App".

import { type CSSProperties, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { Command } from "cmdk";
import { Dialog as DialogPrimitive } from "radix-ui";
import {
  ArchiveRestore, ArrowDownAZ, ArrowRight, ArrowUpDown, CalendarPlus, Check, ChevronRight, Clock, CopyPlus, CornerDownLeft, ExternalLink, Folder,
  FolderInput, History, KeyRound, LayoutList, Link, type LucideIcon, Navigation, Palette, Pencil, RefreshCw, Search, SearchX, Settings2, Tag,
  TextCursorInput, Timer, Trash2, UserRound, Vault, X,
} from "lucide-react";

import { api, errorMessage } from "@/api";
import type { EntryDetail, EntryQuery, EntrySummary, GroupId, GroupNode, Scope, SortOrder, VaultId } from "@/bindings";
import { keys, useEntry, useGroups, usePaletteSearch, useTotpCode, useWorkspace } from "@/api/queries";
import { colorVar, Kbd, toast } from "@/kit";
import { hostOf } from "@/lib/format";
import { comboLabel, type Combo, matchesCombo, parseCombo, SHORTCUTS, shownCombo, useShortcuts } from "@/lib/shortcuts";
import { facetCopies } from "@/screens/plugins/commands";
import { facetIcon } from "@/screens/plugins/FacetSection";
import { openHistory } from "@/screens/entry-history/open";
import { copyField, deleteEntry, duplicateEntry, openUrl, restoreEntries } from "@/screens/vault-browser/actions";
import { EntryAvatar } from "@/screens/vault-browser/EntryList";
import { type AppCommand, useAppCommands } from "@/shell/commands";
import { onSmartList, smartListName } from "@/shell/smartLists";
import { useShell } from "@/shell/state";
import { showView, useView } from "@/shell/view";

import { type Jump, type JumpKind, jumpTargets } from "./jumps";
import { entriesIn, moveTargets } from "./move";
import { entryUse, forgetLockedEntries, recentUses, rememberUse } from "./recent";
import { foundEntries, highlightRuns, isConfident, orderSections, rankByTitle } from "./rank";

import "./palette.css";

/** An action the palette lists: a registered command, one of the palette's own, or one of an
 * Entry's actions. */
interface Action {
  kind: "action";
  /** Unique in the list. */
  value: string;
  title: string;
  section: string;
  icon?: LucideIcon;
  shortcut?: string;
  enabled: boolean;
  /** On the right, before the keys: a value ("arthur-er"), a TOTP code, a count. */
  trail?: ReactNode;
  /** Opens a page of the palette rather than running and closing. */
  page?: boolean;
  /** A ticked option, such as the sort order in use. */
  checked?: boolean;
  /** In red: deleting. */
  danger?: boolean;
  /** How deep a Group is in its Vault, on the move page. */
  depth?: number;
  /** Matched characters of the title. */
  positions?: number[];
  score?: number;
  /** A colour's dot before the title, for going to a colour. */
  color?: string;
  run: () => void;
}

interface EntryItem {
  kind: "entry";
  value: string;
  entry: EntrySummary;
  positions: number[];
  score: number;
}

type Item = Action | EntryItem;

interface Section {
  key: string;
  heading: ReactNode;
  items: Item[];
}

type Page =
  | { kind: "entry"; entry: EntrySummary }
  | { kind: "sort" }
  | { kind: "fields"; entry: EntrySummary }
  /** Every place to go to. */
  | { kind: "go" }
  /** The Groups to move the Entry to; Escape goes back to `from`. */
  | { kind: "move"; entry: EntrySummary; from: Page | null };

const SORTS: { order: SortOrder; name: string; phrase: string; icon: LucideIcon }[] = [
  { order: "title", name: "Title", phrase: "title", icon: ArrowDownAZ },
  { order: "username", name: "Username", phrase: "username", icon: UserRound },
  { order: "url", name: "URL", phrase: "URL", icon: Link },
  { order: "created", name: "Creation time", phrase: "creation time", icon: CalendarPlus },
  { order: "modified", name: "Last change", phrase: "last change", icon: Clock },
];

const MASK = "••••••••••";

/** Every Entry of the unlocked Vaults, outside their Recycle Bins: where Recent reads its Entries. */
const EVERY_ENTRY: EntryQuery = { scope: { kind: "allVaults" }, search: "", sort: "title", reversed: false };

/** Has the palette's Recent forget a Vault's Entries as the Vault locks, open or not: mounted
 * with the shell. */
export function useRecentForgetsLocked() {
  const vaults = useWorkspace().data?.vaults;
  const unlocked = vaults
    ?.filter((vault) => vault.state === "unlocked")
    .map((vault) => vault.id)
    .join(",");
  useEffect(() => {
    if (unlocked !== undefined) forgetLockedEntries(new Set(unlocked ? unlocked.split(",").map(Number) : []));
  }, [unlocked]);
}

export function CommandPalette({ onClose }: { onClose: () => void }) {
  const { state, actions } = useShell();
  const view = useView();
  const client = useQueryClient();
  const snapshot = useWorkspace().data;
  const selectedKey = view?.entry ?? null;
  const selected = useEntry(selectedKey?.vault, selectedKey?.entry).data;
  const registered = useAppCommands();
  // Its own keys for an Entry's copies are the user's too.
  useShortcuts();
  const [query, setQuery] = useState("");
  const [page, setPage] = useState<Page | null>(null);
  const [highlighted, setHighlighted] = useState("");
  const input = useRef<HTMLInputElement>(null);

  const pageEntry = page && page.kind !== "sort" && page.kind !== "go" ? page.entry : null;
  const pageDetail = useEntry(pageEntry?.vault, pageEntry?.id).data;
  const moveGroups = useGroups(page?.kind === "move" ? page.entry.vault : undefined).data;
  const unlocked = (snapshot?.vaults ?? []).filter((vault) => vault.state === "unlocked");
  // What the palette ran lately. Of an Entry it knows only which one, so what shows of it is read
  // afresh: one renamed shows its new title, and one gone to the Recycle Bin or deleted isn't
  // listed.
  const recent = recentUses(new Set(unlocked.map((vault) => vault.id)));
  const recentEntries = useQuery({
    queryKey: keys.entries(EVERY_ENTRY),
    queryFn: () => api.listEntries(EVERY_ENTRY),
    enabled: recent.some((use) => use.entry !== undefined),
  });
  const trees = useQueries({ queries: unlocked.map((vault) => ({ queryKey: keys.groups(vault.id), queryFn: () => api.listGroups(vault.id) })) });
  const groupTrees = new Map<VaultId, GroupNode>(unlocked.flatMap((vault, index) => (trees[index]?.data ? [[vault.id, trees[index].data] as const] : [])));
  const jumps = jumpTargets(snapshot?.vaults ?? [], groupTrees, snapshot?.tags ?? []);

  /** Selects an Entry in the list (keeping the scope when it shows the Entry) and its detail, then
   * runs `then`, once the Entry editor lets the user leave unsaved changes. */
  const goTo = (entry: EntrySummary, then?: () => void) =>
    actions.leave(() => {
      const scope: Scope = view && scopeShows(view.scope, entry) ? view.scope : { kind: "vault", vault: entry.vault };
      showView({ scope, entry: { vault: entry.vault, entry: entry.id } });
      actions.showBrowser();
      then?.();
    });

  /** Shows a place's Entries in the list, once the Entry editor lets the user leave. */
  const goToPlace = (scope: Scope) =>
    actions.leave(() => {
      showView({ scope, entry: null });
      actions.showBrowser();
    });

  const jumpAction = (jump: Jump, section: string): Action => ({
    kind: "action", value: `go:${jump.key}`, section, title: jump.title, icon: JUMP_ICONS[jump.kind], enabled: true,
    color: jump.color && colorVar(jump.color),
    trail: <span className="ctx">{[JUMP_KINDS[jump.kind], jump.vaultName].filter(Boolean).join(" · ")}</span>,
    run: () => goToPlace(jump.scope),
  });

  const moveEntry = async (entry: EntrySummary, to: GroupId, name: string) => {
    try {
      await api.moveEntry(entry.vault, entry.id, to);
      toast(<>Moved <b>{entry.title}</b> to {name}</>, { icon: FolderInput });
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };

  const entryActions = (entry: EntrySummary, detail: EntryDetail | undefined, section: string): Action[] => {
    const id = `${entry.vault}:${entry.id}`;
    const list: Action[] = [
      { kind: "action", value: `act:${id}:password`, section, title: "Copy password", icon: KeyRound, shortcut: "copyPassword", enabled: entry.hasPassword, trail: <span className="pal-mono">{MASK}</span>, run: () => void copyField(entry.vault, entry.id, { kind: "password" }, "Password") },
      { kind: "action", value: `act:${id}:username`, section, title: "Copy username", icon: UserRound, shortcut: "copyUsername", enabled: entry.username !== "", trail: entry.username && <span className="ctx">{entry.username}</span>, run: () => void copyField(entry.vault, entry.id, { kind: "username" }, "Username") },
    ];
    if (entry.hasTotp) {
      list.push({ kind: "action", value: `act:${id}:totp`, section, title: "Copy TOTP code", icon: Timer, shortcut: "copyTotp", enabled: true, trail: <TotpTrail entry={entry} />, run: () => void copyField(entry.vault, entry.id, { kind: "totp" }, "TOTP code") });
    }
    facetCopies(detail).forEach(({ facet, command, field, enabled }) => {
      // The Plugin's text ("Visa •••• 1111"), a value, or a mask: never a protected value.
      const shown = field.text ?? field.value;
      list.push({
        kind: "action", value: `act:${id}:plugin:${facet.plugin}:${facet.facet}:${command.id}`, section, title: command.title, icon: facetIcon(facet.icon),
        shortcut: command.shortcut ?? undefined, enabled,
        trail: enabled && (shown !== null ? <span className={field.kind === "text" ? "ctx" : "pal-mono"}>{shown}</span> : <span className="pal-mono">{MASK}</span>),
        run: () => field.index !== null && void copyField(entry.vault, entry.id, { kind: "customField", name: field.name }, field.name),
      });
    });
    customFieldsOf(detail).forEach(({ field, index }) =>
      list.push({ kind: "action", value: `act:${id}:field:${index}`, section, title: `Copy ${field.name}`, icon: TextCursorInput, enabled: !field.isEmpty, trail: <span className="ctx">Custom field</span>, run: () => void copyField(entry.vault, entry.id, { kind: "customField", name: field.name }, field.name) }),
    );
    if (entry.url) {
      list.push({ kind: "action", value: `act:${id}:url`, section, title: `Open ${hostOf(entry.url)}`, icon: ExternalLink, enabled: true, run: () => openUrl(entry.vault, entry.id) });
    }
    list.push(
      { kind: "action", value: `act:${id}:goto`, section, title: "Show in the Entry list", icon: ArrowRight, enabled: true, run: () => goTo(entry) },
      { kind: "action", value: `act:${id}:edit`, section, title: "Edit Entry", icon: Pencil, shortcut: SHORTCUTS.edit.at(-1), enabled: true, run: () => goTo(entry, actions.editEntry) },
      {
        kind: "action", value: `act:${id}:history`, section, title: "Show Entry history", icon: History, shortcut: "history", enabled: true,
        trail: detail && detail.historyCount > 0 && <span className="ctx">{detail.historyCount} versions</span>,
        run: () => goTo(entry, () => openHistory(actions)),
      },
      moveAction(entry, section, page),
      entry.inRecycleBin
        ? { kind: "action", value: `act:${id}:restore`, section, title: "Restore Entry", icon: ArchiveRestore, enabled: true, run: () => restoreEntries([{ vault: entry.vault, entry: entry.id }], actions, entry.title) }
        : { kind: "action", value: `act:${id}:duplicate`, section, title: "Duplicate Entry", icon: CopyPlus, shortcut: "duplicateEntry", enabled: true, run: () => duplicateEntry(entry.vault, entry.id, actions, undefined, client) },
      { kind: "action", value: `act:${id}:delete`, section, title: "Delete Entry", icon: Trash2, enabled: true, danger: true, run: () => void deleteEntry(entry.vault, entry.id, actions) },
      { kind: "action", value: `act:${id}:vault`, section, title: "Vault settings", icon: Settings2, enabled: true, trail: <span className="ctx">{entry.vaultName}</span>, run: () => actions.openVaultSettings(entry.vault) },
    );
    return list;
  };

  const moveAction = (entry: EntrySummary, section: string, from: Page | null, value = `act:${entry.vault}:${entry.id}:move`): Action => ({
    kind: "action", value, section, title: "Move to Group…", icon: FolderInput, enabled: true, page: true,
    trail: <span className="ctx">{entry.groupName}</span>,
    run: () => openPage({ kind: "move", entry, from }),
  });

  /** The move page's Groups: the Entry's own ticked, the others moving it there. */
  const moveActions = (entry: EntrySummary): Action[] =>
    moveGroups
      ? moveTargets(moveGroups, entry.group).map(({ group, depth, current }) => ({
          kind: "action", value: `move:${group.id}`, section: "", title: group.name, icon: depth === 0 ? Vault : Folder, enabled: true, depth,
          checked: current, trail: <span className="ctx">{current ? "Current" : entriesIn(group)}</span>,
          run: () => !current && void moveEntry(entry, group.id, group.name),
        }))
      : [];

  // The palette's own commands: pages for the sort order, the custom fields and moving the
  // selected Entry, and syncing.
  const builtIns = (searching: boolean): Action[] => {
    const list: Action[] = [];
    if (selected && customFieldsOf(selected).length > 0) {
      list.push({ kind: "action", value: "own:fields", section: "Entry", title: "Copy custom field…", icon: TextCursorInput, enabled: true, page: true, run: () => openPage({ kind: "fields", entry: selected }) });
    }
    // From the Recycle Bin too: moving an Entry out of it restores it to the Group picked.
    if (selected) list.push(moveAction(selected, "Entry", null, "own:move"));
    if (snapshot?.vaults.some((vault) => vault.syncStatus !== null)) {
      list.push({ kind: "action", value: "own:sync", section: "Vaults", title: "Sync Dropbox Vaults now", icon: RefreshCw, enabled: true, run: () => void api.syncNow().catch((error) => toast(errorMessage(error), { icon: "error" })) });
    }
    if (searching) list.push(...jumps.map((jump) => jumpAction(jump, "Go to")));
    else list.push({ kind: "action", value: "own:go", section: "Go to", title: "Go to…", icon: Navigation, enabled: true, page: true, trail: <span className="ctx">Vaults, Groups, tags…</span>, run: () => openPage({ kind: "go" }) });
    if (searching) list.push(...SORTS.map((sort) => sortAction(sort, "View")));
    else {
      const current = SORTS.find((sort) => sort.order === state.sort);
      list.push({ kind: "action", value: "own:sort", section: "View", title: "Sort Entries by…", icon: ArrowUpDown, enabled: true, page: true, trail: <span className="ctx">{current?.name}</span>, run: () => openPage({ kind: "sort" }) });
    }
    return list;
  };

  const sortAction = (sort: (typeof SORTS)[number], section: string, short = false): Action => ({
    kind: "action", value: `own:sort:${sort.order}`, section, title: short ? sort.name : `Sort Entries by ${sort.phrase}`, icon: sort.icon, enabled: true,
    checked: state.sort === sort.order, run: () => actions.setSort(sort.order),
  });

  const searching = query.trim() !== "";
  const commandActions: Action[] = registered
    // Up, Down, First and Last are for the keys: listed only when searched for.
    .filter((command) => !command.hidden && (searching || command.section !== "Navigation"))
    .map((command) => fromCommand(command, searching && selected && command.section === "Entry" ? selected.title : undefined));

  /** The actions the page lists, which a query ranks. */
  function listed(): Action[] {
    if (page?.kind === "sort") return SORTS.map((sort) => sortAction(sort, "", true));
    if (page?.kind === "move") return moveActions(page.entry);
    if (page?.kind === "go") return jumps.map((jump) => jumpAction(jump, ""));
    if (page) {
      const all = entryActions(page.entry, pageDetail, "");
      return page.kind === "fields" ? all.filter((action) => action.value.includes(":field:")) : all;
    }
    return [...commandActions, ...builtIns(searching)];
  }
  const all = listed();
  // The backend matches the actions' titles and finds the Entries, as the Entry list's search.
  const matched = usePaletteSearch(query, [...new Set(all.map((action) => action.title))]);
  const rankActions = (actions: readonly Action[]): Action[] =>
    matched.data ? rankByTitle(actions, matched.data.names).map(({ item, score, positions }) => ({ ...item, score, positions })) : [];

  const sections = buildSections();

  function buildSections(): Section[] {
    if (page?.kind === "move") {
      // Ranked by name, the tree's indent would mislead.
      return [{ key: "move", heading: null, items: searching ? rankActions(all).map((action) => ({ ...action, depth: 0 })) : all }];
    }
    if (page) return [{ key: page.kind === "sort" || page.kind === "go" ? page.kind : "page", heading: null, items: searching ? rankActions(all) : all }];
    if (!searching) {
      const recent = recentItems();
      const sections = orderSections(all.map((action) => action.section)).map((section) => ({
        key: section,
        heading: section === "Entry" && selected ? <EntryHeading entry={selected} /> : section,
        items: inOrder(all.filter((action) => action.section === section)),
      }));
      return recent.length ? [{ key: "recent", heading: "Recent", items: recent }, ...sections] : sections;
    }
    const rankedAll = rankActions(all);
    // Places to go to under their own heading, the best few.
    const ranked = rankedAll.filter((action) => !action.value.startsWith("go:"));
    const places = rankedAll.filter((action) => action.value.startsWith("go:")).slice(0, PLACES_SHOWN);
    const found = matched.data ? foundEntries(matched.data.entries) : [];
    const more = matched.data?.more ?? 0;
    const entrySection: Section | null = found.length
      ? {
          key: "entries",
          heading: "Entries",
          items: [
            ...found.map(({ item, score, positions }): Item => ({ kind: "entry", value: `entry:${item.vault}:${item.id}`, entry: item, positions, score })),
            ...(more > 0 ? [moreAction(more)] : []),
          ],
        }
      : null;
    const placeSection: Section | null = places.length ? { key: "places", heading: "Go to", items: places } : null;
    const top = found[0];
    const actionsFor: Section | null =
      top && isConfident(found)
        ? {
            key: "actionsFor",
            heading: <EntryHeading entry={top.item} prefix="Actions for " />,
            items: entryActions(top.item, undefined, "").filter((action) => /:(password|username|totp|url)$/.test(action.value)),
          }
        : null;
    const commandSection: Section | null = ranked.length ? { key: "commands", heading: "Commands", items: ranked } : null;
    const commandsFirst = commandSection && entrySection && (ranked[0]?.score ?? 0) > found[0]!.score;
    const ordered = commandsFirst ? [commandSection, entrySection, actionsFor, placeSection] : [entrySection, actionsFor, commandSection, placeSection];
    return ordered.filter((section): section is Section => section !== null);
  }

  /** "N more matches", past the Entries listed: shows them all in the Entry list. */
  function moreAction(more: number): Action {
    return {
      kind: "action", value: "own:moreEntries", section: "", title: more === 1 ? "1 more match" : `${more} more matches`, icon: Search, enabled: true,
      trail: <span className="ctx">Show all in the Entry list</span>,
      run: () =>
        actions.leave(() => {
          actions.setSearch(query.trim());
          showView({ scope: { kind: "allVaults" }, entry: null });
          actions.showBrowser();
        }),
    };
  }

  /** What the palette ran lately, best first: commands still listed, places still there to go
   * to, and Entries of unlocked Vaults as they are now. */
  function recentItems(): Item[] {
    const byValue = new Map([...jumps.map((jump) => jumpAction(jump, "Go to")), ...all].map((action) => [action.value, action]));
    const entries = new Map((recentEntries.data ?? []).map((entry) => [entryUse({ vault: entry.vault, entry: entry.id }), entry]));
    return recent.flatMap(({ value, entry }): Item[] => {
      if (entry) {
        const now = entries.get(value);
        return now ? [{ kind: "entry", value: `recent:${value}`, entry: now, positions: [], score: 0 }] : [];
      }
      const action = byValue.get(value);
      return action?.enabled ? [{ ...action, value: `recent:${value}` }] : [];
    });
  }

  const items = sections.flatMap((section) => section.items);
  const firstEnabled = items.find((item) => item.kind === "entry" || item.enabled)?.value ?? "";
  const highlightedItem = items.find((item) => item.value === highlighted);
  // A new query or page highlights its first item, again once the query's matches come.
  const shown = `${page?.kind ?? ""}:${query}:${matched.isPlaceholderData}`;
  useEffect(() => setHighlighted(firstEnabled), [shown]);
  useEffect(() => {
    if (!highlightedItem && firstEnabled) setHighlighted(firstEnabled);
  }, [highlightedItem, firstEnabled]);

  function openPage(next: Page | null) {
    setPage(next);
    setQuery("");
    input.current?.focus();
  }

  /** Escape and Backspace leave a page for the one it came from. */
  const back = () => openPage(page?.kind === "move" ? page.from : null);

  const run = (item: Item) => {
    // What the palette's first page runs is remembered for its Recent section, and a place gone
    // to from "Go to…" as one typed for is.
    const value = item.value.replace(/^recent:/, "");
    const remembered = page === null ? /^(cmd|own|go):/.test(value) : page.kind === "go" && value.startsWith("go:");
    if (page === null && item.kind === "entry") {
      const key = { vault: item.entry.vault, entry: item.entry.id };
      rememberUse(entryUse(key), key);
    } else if (item.kind === "action" && item.enabled && !item.page && remembered) rememberUse(value);
    if (item.kind === "entry") return openPage({ kind: "entry", entry: item.entry });
    if (!item.enabled) return;
    if (item.page) return item.run();
    onClose();
    item.run();
  };

  const runOnEntry = (entry: EntrySummary, what: "password" | "username" | "totp" | "url") => {
    if (what === "url") {
      onClose();
      return openUrl(entry.vault, entry.id);
    }
    onClose();
    if (what === "password") void copyField(entry.vault, entry.id, { kind: "password" }, "Password");
    else if (what === "username") void copyField(entry.vault, entry.id, { kind: "username" }, "Username");
    else void copyField(entry.vault, entry.id, { kind: "totp" }, "TOTP code");
  };

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.key === "Tab") {
      event.preventDefault();
      return;
    }
    if (event.key === "Backspace" && query === "" && page) {
      event.preventDefault();
      back();
      return;
    }
    // A Plugin command's keys run it on the Entry whose actions show.
    if (page?.kind === "entry" && pageDetail) {
      const copy = facetCopies(pageDetail).find(({ command, enabled }) => enabled && command.shortcut !== null && matchesCombo(event, parseCombo(command.shortcut)));
      if (copy && copy.field.index !== null) {
        event.preventDefault();
        onClose();
        void copyField(page.entry.vault, page.entry.id, { kind: "customField", name: copy.field.name }, copy.field.name);
        return;
      }
    }
    const target = highlightedItem?.kind === "entry" ? highlightedItem.entry : page?.kind === "entry" ? page.entry : null;
    // Ctrl or Shift + Enter goes straight to the Entry in the list.
    if (target && event.key === "Enter" && (event.ctrlKey || event.metaKey || event.shiftKey)) {
      event.preventDefault();
      onClose();
      goTo(target);
      return;
    }
    // Ctrl C / B / T, or the keys the user gave them, copy from the highlighted Entry, or the one
    // whose actions show, unless text is selected in the query. Keys that type or edit the query
    // stay the query's.
    if (target && input.current?.selectionStart === input.current?.selectionEnd) {
      const copies = [["password", SHORTCUTS.copyPassword], ["username", SHORTCUTS.copyUsername], ["totp", SHORTCUTS.copyTotp]] as const;
      const pressed = (combos: readonly string[]) => combos.some((text) => !editsQuery(parseCombo(text)) && matchesCombo(event, parseCombo(text)));
      const field = copies.find(([, combos]) => pressed(combos))?.[0];
      if (field && (field !== "totp" || target.hasTotp)) {
        event.preventDefault();
        runOnEntry(target, field);
      }
    }
  };

  const placeholder =
    page?.kind === "entry" ? `Search actions for ${page.entry.title}…`
    : page?.kind === "fields" ? "Pick a custom field…"
    : page?.kind === "move" ? "Pick a Group…"
    : page?.kind === "go" ? "Go to a Vault, Group, Smart list, tag or colour…"
    : page ? "Pick a sort order…"
    : "Type a command or search Entries…";

  return (
    <DialogPrimitive.Root open onOpenChange={(open) => !open && onClose()}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="scrim pal-scrim">
          <DialogPrimitive.Content
            className="pal"
            aria-describedby={undefined}
            onEscapeKeyDown={(event) => {
              if (page) {
                event.preventDefault();
                back();
              }
            }}
            onOpenAutoFocus={(event) => {
              event.preventDefault();
              input.current?.focus();
            }}
          >
            <DialogPrimitive.Title className="sr-only">Command palette</DialogPrimitive.Title>
            <Command shouldFilter={false} loop vimBindings={false} value={highlighted} onValueChange={setHighlighted} onKeyDown={onKeyDown} label="Command palette">
              <div className="pal-ctx">
                <ContextChips page={page} selected={selected} onBack={back} scopeName={scopeName(view?.scope, snapshot?.vaults)} />
              </div>
              <div className="pal-q">
                <Command.Input ref={input} value={query} onValueChange={setQuery} placeholder={placeholder} autoComplete="off" spellCheck={false} />
              </div>
              <Command.List className="pal-list" label="Commands and Entries">
                {items.length === 0 && !(searching && matched.isPending) && (
                  <div className="pal-empty">
                    <SearchX />
                    <div>{page?.kind === "move" ? "No matching Groups" : page?.kind === "go" ? "No matching places" : page ? "No matching actions" : "No matching commands"}</div>
                    {query.trim() && <div className="subtle">Nothing matches “{query.trim()}”{page ? "." : " in commands or Entries."}</div>}
                  </div>
                )}
                {sections.map((section) =>
                  section.heading === null ? (
                    <Command.Group key={section.key}>{section.items.map((item) => renderItem(item))}</Command.Group>
                  ) : (
                    <Command.Group key={section.key} heading={section.heading}>
                      {section.items.map((item) => renderItem(item))}
                    </Command.Group>
                  ),
                )}
              </Command.List>
              <Footer item={highlightedItem} inPage={page !== null} moving={page?.kind === "move"} />
            </Command>
          </DialogPrimitive.Content>
        </DialogPrimitive.Overlay>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );

  function renderItem(item: Item) {
    if (item.kind === "entry") {
      const { entry } = item;
      const isHighlighted = item.value === highlighted;
      const place = entry.groupName && entry.groupName !== entry.vaultName ? `${entry.vaultName} / ${entry.groupName}` : entry.vaultName;
      return (
        <Command.Item key={item.value} value={item.value} className="pi" onSelect={() => run(item)}>
          <EntryAvatar entry={entry} size={20} />
          <span className="lbl fit">
            <Marked text={entry.title} positions={item.positions} />
          </span>
          <span className="sub">{entry.username || entry.label}</span>
          <span className="trail">
            {isHighlighted ? (
              <>
                {entry.username && <QuickAction label={withKeys("Copy username", "copyUsername")} icon={UserRound} onClick={() => runOnEntry(entry, "username")} />}
                {entry.hasPassword && <QuickAction label={withKeys("Copy password", "copyPassword")} icon={KeyRound} onClick={() => runOnEntry(entry, "password")} />}
                {entry.hasTotp && <QuickAction label={withKeys("Copy TOTP code", "copyTotp")} icon={Timer} onClick={() => runOnEntry(entry, "totp")} />}
                {entry.url && <QuickAction label={`Open ${hostOf(entry.url)}`} icon={ExternalLink} onClick={() => runOnEntry(entry, "url")} />}
                <QuickAction label="Actions (Enter)" icon={CornerDownLeft} onClick={() => openPage({ kind: "entry", entry })} />
              </>
            ) : (
              <span className="ctx">{place}</span>
            )}
          </span>
        </Command.Item>
      );
    }
    const Icon = item.icon;
    return (
      <Command.Item
        key={item.value}
        value={item.value}
        className={item.danger ? "pi danger" : "pi"}
        disabled={!item.enabled}
        onSelect={() => run(item)}
        style={item.depth ? { paddingLeft: 12 + (item.depth - 1) * 16 } : undefined}
      >
        {Icon && <Icon />}
        {item.color && <span className="dot pal-dot" style={{ background: item.color }} />}
        <span className="lbl">
          <Marked text={item.title} positions={item.positions ?? []} />
        </span>
        <span className="trail">
          {item.trail}
          {item.checked && <Check className="tick" />}
          {item.shortcut && <Kbd combo={item.shortcut} />}
          {item.page && <ChevronRight className="chev" />}
        </span>
      </Command.Item>
    );
  }
}

/** The places to go to listed while searching. */
const PLACES_SHOWN = 5;

const JUMP_ICONS: Record<JumpKind, LucideIcon> = { vault: Vault, group: Folder, smartList: LayoutList, recycleBin: Trash2, tag: Tag, color: Palette };
const JUMP_KINDS: Record<JumpKind, string> = { vault: "Vault", group: "Group", smartList: "Smart list", recycleBin: "", tag: "", color: "" };

/** Keys the query takes: ones that type a character or move through and edit it, without Ctrl,
 * Alt or Cmd. A copy shortcut on one of them is left to the query. */
export function editsQuery(combo: Combo): boolean {
  if (combo.ctrl || combo.meta || combo.alt) return false;
  return combo.key.length === 1 || ["space", "backspace", "delete", "arrowleft", "arrowright", "home", "end", "enter", "tab", "escape", "arrowup", "arrowdown"].includes(combo.key);
}

/** "Copy password (Ctrl C)", with the keys the user gave the shortcut. */
function withKeys(label: string, shortcut: "copyPassword" | "copyUsername" | "copyTotp"): string {
  const combo = shownCombo(shortcut);
  return combo ? `${label} (${comboLabel(combo).join(" ")})` : label;
}

function fromCommand(command: AppCommand, entryTitle: string | undefined): Action {
  return {
    kind: "action",
    value: `cmd:${command.id}`,
    title: command.title,
    section: command.section,
    icon: command.icon,
    shortcut: command.shortcut?.[0],
    enabled: command.enabled ?? true,
    trail: entryTitle !== undefined ? <EntryContext title={entryTitle} /> : undefined,
    run: command.run,
  };
}

/** The selected Entry's name beside its commands while searching (listed by section, the
 * heading says it). */
function EntryContext({ title }: { title: string }) {
  return <span className="ctx">{title}</span>;
}

/** The fields to copy, by their index in the Entry: those TOTP settings are kept in are the TOTP
 * code's while the Entry has TOTP, and those a Plugin's command copies are that command's. */
function customFieldsOf(entry: EntryDetail | undefined) {
  const byPlugins = new Set(facetCopies(entry).map(({ field }) => field.index));
  return (entry?.customFields ?? []).flatMap((field, index) => ((entry?.totp && field.totpStorage) || byPlugins.has(index) ? [] : [{ field, index }]));
}

/** Commands the palette puts first in their section, as the prototype lists them, and last. */
const FIRST = ["cmd:copyPassword", "cmd:copyUsername", "cmd:copyTotp", "own:fields", "cmd:editEntry", "cmd:showHistory"];
const LAST = ["own:move", "cmd:deleteEntry"];

/** A section's actions: the known ones in the prototype's order, Plugins' commands after the
 * Entry's own copies, the others as registered. */
function inOrder(actions: Action[]): Action[] {
  const rank = (action: Action) => {
    const first = FIRST.indexOf(action.value);
    if (first >= 0) return first - FIRST.length;
    if (action.value.startsWith("cmd:plugin:")) return FIRST.indexOf("cmd:copyTotp") - FIRST.length + 0.5;
    const last = LAST.indexOf(action.value);
    return last >= 0 ? 1 + last : 0;
  };
  return actions.map((action, index) => ({ action, index })).sort((a, b) => rank(a.action) - rank(b.action) || a.index - b.index).map(({ action }) => action);
}

/** Whether the list showing `scope` shows the Entry. */
function scopeShows(scope: Scope, entry: EntrySummary): boolean {
  switch (scope.kind) {
    case "allVaults":
      return true;
    case "vault":
      return scope.vault === entry.vault;
    case "group":
      return scope.vault === entry.vault && scope.group === entry.group;
    case "smartList":
      return scope.vault === entry.vault && !entry.inRecycleBin && onSmartList(scope.list, entry, Date.now() / 1000);
    case "tag":
      return entry.tags.includes(scope.tag);
    case "color":
      return entry.color === scope.color;
  }
}

function scopeName(scope: Scope | undefined, vaults: readonly { id: number; name: string }[] | undefined): string | null {
  if (!scope) return null;
  switch (scope.kind) {
    case "allVaults":
      return "All Entries";
    case "tag":
      return scope.tag;
    case "color":
      return scope.color[0]!.toUpperCase() + scope.color.slice(1);
    case "smartList":
      return smartListName(scope.list);
    default:
      return vaults?.find((vault) => vault.id === scope.vault)?.name ?? null;
  }
}

function ContextChips({ page, selected, scopeName, onBack }: { page: Page | null; selected: EntrySummary | undefined; scopeName: string | null; onBack: () => void }) {
  const back = (
    <button type="button" className="x" aria-label="Back" onClick={onBack}>
      <X />
    </button>
  );
  if (page?.kind === "sort" || page?.kind === "go") {
    return (
      <span className="pal-chip plain is-page">
        {page.kind === "sort" ? <ArrowUpDown /> : <Navigation />}
        <span>{page.kind === "sort" ? "Sort Entries by…" : "Go to…"}</span>
        {back}
      </span>
    );
  }
  if (page?.kind === "move") {
    return (
      <>
        <span className="pal-chip">
          <EntryAvatar entry={page.entry} size={16} />
          <span>{page.entry.title}</span>
        </span>
        <span className="pal-chip-sep">
          <ChevronRight />
        </span>
        <span className="pal-chip plain is-page">
          <FolderInput />
          <span>Move to Group</span>
          {back}
        </span>
      </>
    );
  }
  if (page) {
    return (
      <span className="pal-chip is-page">
        <EntryAvatar entry={page.entry} size={16} />
        <span>{page.kind === "fields" ? `Custom fields of ${page.entry.title}` : page.entry.title}</span>
        {back}
      </span>
    );
  }
  const vault = selected?.vaultName ?? scopeName;
  return (
    <>
      {vault && (
        <span className="pal-chip plain">
          <Vault />
          <span>{vault}</span>
        </span>
      )}
      {selected && (
        <>
          <span className="pal-chip-sep">
            <ChevronRight />
          </span>
          <span className="pal-chip">
            <EntryAvatar entry={selected} size={16} />
            <span>{selected.title}</span>
          </span>
        </>
      )}
    </>
  );
}

function EntryHeading({ entry, prefix = "" }: { entry: EntrySummary; prefix?: string }) {
  return (
    <>
      <EntryAvatar entry={entry} size={16} />
      <span className="truncate">
        {prefix}
        {entry.title}
      </span>
    </>
  );
}

function Marked({ text, positions }: { text: string; positions: readonly number[] }) {
  if (positions.length === 0) return <>{text}</>;
  return (
    <>
      {highlightRuns(text, positions).map((run, index) => (run.matched ? <mark key={index}>{run.text}</mark> : <span key={index}>{run.text}</span>))}
    </>
  );
}

function QuickAction({ label, icon: Icon, onClick }: { label: string; icon: LucideIcon; onClick: () => void }) {
  return (
    <button
      type="button"
      className="pal-qa"
      title={label}
      aria-label={label}
      // The query keeps the focus.
      onMouseDown={(event) => event.preventDefault()}
      onClick={(event) => {
        event.stopPropagation();
        onClick();
      }}
    >
      <Icon />
    </button>
  );
}

/** The Entry's TOTP code as it runs, beside Copy TOTP code. */
function TotpTrail({ entry }: { entry: EntrySummary }) {
  const totp = useTotpCode(entry.vault, entry.id).data;
  const [now, setNow] = useState(() => Date.now());
  // When the code came, which its seconds left count from.
  const fetchedAt = useMemo(() => (totp ? Date.now() : 0), [totp]);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(timer);
  }, []);
  if (!totp) return null;
  const left = Math.max(0, totp.remaining - Math.floor((now - fetchedAt) / 1000));
  const half = Math.ceil(totp.code.length / 2);
  return (
    <span className="pal-totp">
      <span className="ring" style={{ "--p": left / totp.period } as CSSProperties} />
      {totp.code.slice(0, half)} {totp.code.slice(half)}
    </span>
  );
}

function Footer({ item, inPage, moving }: { item: Item | undefined; inPage: boolean; moving: boolean }) {
  const hint = (keys: ReactNode, label: string) => (
    <span className="h">
      {keys}
      <span>{label}</span>
    </span>
  );
  const keys = (...names: string[]) => (
    <span className="kbds">
      {names.map((name) => (
        <kbd key={name}>{name}</kbd>
      ))}
    </span>
  );
  return (
    <div className="pal-foot">
      {item?.kind === "entry" ? (
        <>
          {hint(keys("↵"), "Actions")}
          {hint(<Kbd combo="Ctrl Enter" />, "Show in list")}
          {item.entry.hasPassword && hint(<Kbd combo="copyPassword" />, "Copy password")}
          {item.entry.hasTotp && hint(<Kbd combo="copyTotp" />, "Copy TOTP")}
        </>
      ) : item ? (
        <>
          {hint(keys("↑", "↓"), "Navigate")}
          {hint(keys("↵"), item.page ? "Open" : moving ? "Move here" : "Run")}
        </>
      ) : (
        hint(keys("⌫"), "Edit query")
      )}
      <span className="spacer" />
      {hint(keys("Esc"), inPage ? "Back" : "Close")}
    </div>
  );
}
