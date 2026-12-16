// Vault browser C's Entry list: search, sort, and the Entries under a heading per Group, the
// keyboard moving through them. A search highlights what the backend's matching found in each
// row's title and username (typos and the starts of words too), and names the other places it
// found the words, such as the notes or a tag, without showing what they hold.

import { type DragEvent, type MouseEvent, useEffect, useMemo, useRef, useState } from "react";
import {
  ArchiveRestore, ArrowDown, ArrowDownToLine, ArrowUp, ArrowUpDown, ArrowUpToLine, ChevronDown, Copy, CopyPlus,
  ExternalLink, FolderInput, FolderPlus, FolderTree, KeyRound, Palette, Paperclip, Plus, Search, SearchX, SquarePen, Tag, Timer,
  Trash2, User, X,
} from "lucide-react";

import { useQueryClient } from "@tanstack/react-query";

import { api, errorMessage } from "@/api";
import type { EntryKey, EntrySummary, FoundIn, GroupId, Scope, SortOrder, VaultId } from "@/bindings";
import { useEntries, useGroups, useWorkspace } from "@/api/queries";
import {
  Badge, Button, colorVar, ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuSub,
  ContextMenuSubContent, ContextMenuSubTrigger, ContextMenuTrigger, EntryIcon, Kbd, Menu, MenuContent, MenuItem,
  MenuLabel, MenuSeparator, MenuTrigger, Popover, PopoverContent, PopoverTrigger, toast, Tooltip,
} from "@/kit";
import { SHORTCUTS, useShortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { useAppCommand } from "@/shell/commands";
import { useKeysActive } from "@/shell/hooks";
import { highlightRuns } from "@/screens/command-palette/rank";
import { findGroup } from "@/screens/dialogs/logic";
import { startNewEntry, useEntryWithChanges } from "@/screens/entry-editor/session";
import { openHistory } from "@/screens/entry-history/open";
import { useShell } from "@/shell/state";
import { useTagColor } from "@/shell/tagColors";
import { showView, useView } from "@/shell/view";

import {
  colorEntries, copyField, deleteEntries, deleteEntry, duplicateEntry, emptyRecycleBin, entriesCount, moveEntries,
  openUrl, restoreEntries, tagEntries,
} from "./actions";
import { ColorItems, CONTEXT_MENU, DROPDOWN_MENU, EntryManageItems } from "./EntryMenuItems";
import { ENTRIES_TYPE, markRange, toggleMark } from "./selection";
import {
  entryKey, FLAT, groupEntries, hidesRecycleBin, isFlat, moveSelection, type Move, sameEntry, spansVaults,
  visibleEntries,
} from "./grouping";

/** What the search takes, on the field's tooltip. */
const SEARCH_HELP = 'Words, "phrases", tag:, url:, user:, group:, has:totp, has:file, is:expired, and - before any to leave out';

/** How many of an Entry's tags its row shows before "+n". */
const TAGS_IN_ROW = 2;

const SORTS: { value: SortOrder; label: string }[] = [
  { value: "title", label: "Title" },
  { value: "username", label: "Username" },
  { value: "url", label: "URL" },
  { value: "modified", label: "Modified" },
  { value: "created", label: "Created" },
];

export function EntryList() {
  const { state, actions } = useShell();
  const client = useQueryClient();
  const view = useView();
  const snapshot = useWorkspace().data;
  const keysActive = useKeysActive();
  const searchField = useRef<HTMLInputElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const scope = view?.scope ?? { kind: "allVaults" as const };
  const query = useEntries({ scope, search: state.search, sort: state.sort, reversed: state.reversed });
  const searching = state.search.trim() !== "";

  const entries = useMemo(
    () => (query.data ?? []).filter((entry) => !(hidesRecycleBin(scope) && entry.inRecycleBin)),
    [query.data, scope],
  );
  const topGroups = useMemo(
    () => new Map((snapshot?.vaults ?? []).flatMap((vault) => (vault.rootGroup ? [[vault.id, vault.rootGroup] as const] : []))),
    [snapshot?.vaults],
  );
  const groups = useMemo(
    () => groupEntries(entries, { topGroups, acrossVaults: spansVaults(scope), searching, flat: isFlat(scope) || !state.grouped }),
    [entries, topGroups, scope, searching, state.grouped],
  );
  const shown = useMemo(() => visibleEntries(groups, collapsed), [groups, collapsed]);
  const selected = view?.entry ?? null;
  const withChanges = useEntryWithChanges();
  // The Entries selected with Ctrl or Shift + click, by `entryKey` (./selection.ts).
  const [marks, setMarks] = useState<ReadonlySet<string>>(new Set());
  const [tagging, setTagging] = useState(false);
  const marked = useMemo(() => entries.filter((entry) => marks.has(entryKey(entry))), [entries, marks]);
  const many = marked.length > 1;
  const markedKeys = useMemo<EntryKey[]>(() => marked.map((entry) => ({ vault: entry.vault, entry: entry.id })), [marked]);
  const clearMarks = () => setMarks((current) => (current.size ? new Set() : current));

  // A new scope or search starts with nothing marked.
  const scopeKey = JSON.stringify(scope);
  useEffect(() => setMarks(new Set()), [scopeKey, state.search]);

  // A list with nothing selected (or the selection gone) selects its first Entry.
  useEffect(() => {
    if (!view || query.isPlaceholderData || !query.data) return;
    if (selected && entries.some((entry) => sameEntry(selected, entry))) return;
    const first = shown[0];
    if (first) showView({ scope: view.scope, entry: { vault: first.vault, entry: first.id } });
    else if (selected) showView({ scope: view.scope, entry: null });
  }, [view, selected, entries, shown, query.isPlaceholderData, query.data]);

  // The selected row stays in sight as the keyboard moves.
  useEffect(() => {
    if (!selected) return;
    body.current
      ?.querySelector(`[data-entry="${CSS.escape(`${selected.vault}:${selected.entry}`)}"]`)
      ?.scrollIntoView({ block: "nearest" });
  }, [selected]);

  const scopeGroups = useGroups(scope.kind === "group" ? scope.vault : undefined).data;
  const placeholder = searchPlaceholder(scope, snapshot?.vaults, scopeGroups);
  const select = (entry: EntrySummary) => {
    // Entry editor A stays until it has asked about unsaved changes.
    if (state.detail !== "edit") actions.showEntry();
    if (view) showView({ scope: view.scope, entry: { vault: entry.vault, entry: entry.id } });
  };
  /** A click on a row: Ctrl or Cmd marks it too, Shift marks the run to it, a plain click
   * selects it alone. A plain press on a marked row waits for the click, so it can start
   * dragging the marked Entries instead. */
  const press = (entry: EntrySummary, event: MouseEvent, phase: "down" | "click") => {
    if (event.button !== 0) return;
    const adding = event.ctrlKey || event.metaKey;
    if (phase === "down") {
      if (adding) {
        event.preventDefault();
        const next = toggleMark(marks, entry, selected);
        setMarks(next);
        if (next.has(entryKey(entry))) select(entry);
      } else if (event.shiftKey) {
        event.preventDefault();
        setMarks(markRange(shown, selected, entry));
      } else if (!(many && marks.has(entryKey(entry)))) {
        clearMarks();
        select(entry);
      }
    } else if (!adding && !event.shiftKey && many && marks.has(entryKey(entry))) {
      clearMarks();
      select(entry);
    }
  };
  const selectedSummary = selected ? entries.find((entry) => sameEntry(selected, entry)) : undefined;
  const inBin = (() => {
    if (view?.scope.kind !== "group") return null;
    const { vault: id, group } = view.scope;
    const vault = snapshot?.vaults.find((candidate) => candidate.id === id);
    return vault?.recycleBin && vault.recycleBin === group ? vault : null;
  })();
  const binTree = useGroups(inBin?.id).data;
  const binNode = binTree && inBin?.recycleBin ? findGroup(binTree, inBin.recycleBin) : null;
  const binCount = binNode?.totalEntries ?? 0;
  const move = (how: Move) => {
    const next = moveSelection(shown, selected, how);
    if (next) select(next);
  };

  useAppCommand({ id: "search", title: "Search Entries", section: "Go to", icon: Search, shortcut: SHORTCUTS.search, run: () => searchField.current?.focus() }, keysActive);
  useAppCommand({ id: "nextEntry", title: "Next Entry", section: "Navigation", icon: ArrowDown, shortcut: SHORTCUTS.nextEntry, run: () => move("next") }, keysActive);
  useAppCommand({ id: "previousEntry", title: "Previous Entry", section: "Navigation", icon: ArrowUp, shortcut: SHORTCUTS.previousEntry, run: () => move("previous") }, keysActive);
  useAppCommand({ id: "firstEntry", title: "First Entry", section: "Navigation", icon: ArrowUpToLine, shortcut: SHORTCUTS.firstEntry, run: () => move("first") }, keysActive);
  useAppCommand({ id: "lastEntry", title: "Last Entry", section: "Navigation", icon: ArrowDownToLine, shortcut: SHORTCUTS.lastEntry, run: () => move("last") }, keysActive);
  useAppCommand(
    {
      id: "deleteEntry",
      title: many ? `Delete ${entriesCount(marked.length)}` : "Delete Entry",
      section: "Entry",
      icon: Trash2,
      shortcut: SHORTCUTS.deleteEntry,
      enabled: selected !== null || many,
      run: () => {
        if (many) deleteEntries(markedKeys, actions);
        else if (selected) void deleteEntry(selected.vault, selected.entry, actions);
      },
    },
    keysActive,
  );
  useAppCommand(
    {
      id: "duplicateEntry",
      title: "Duplicate Entry",
      section: "Entry",
      icon: CopyPlus,
      shortcut: SHORTCUTS.duplicateEntry,
      // Ctrl D in a field of the Entry editor is the editor's: leaving to the copy would ask.
      inFields: false,
      // The core refuses an Entry in the Recycle Bin too, in case the list hasn't loaded yet.
      enabled: selected !== null && !selectedSummary?.inRecycleBin,
      run: () => selected && duplicateEntry(selected.vault, selected.entry, actions, view?.scope, client),
    },
    keysActive,
  );
  useAppCommand(
    {
      id: "restoreEntry",
      title: many ? `Restore ${entriesCount(marked.length)}` : "Restore Entry",
      section: "Entry",
      icon: ArchiveRestore,
      enabled: many ? marked.every((entry) => entry.inRecycleBin) : !!selectedSummary?.inRecycleBin,
      hidden: !(many ? marked.some((entry) => entry.inRecycleBin) : selectedSummary?.inRecycleBin),
      run: () => {
        if (many) restoreEntries(markedKeys, actions);
        else if (selectedSummary) restoreEntries([{ vault: selectedSummary.vault, entry: selectedSummary.id }], actions, selectedSummary.title);
      },
    },
    keysActive,
  );
  useAppCommand(
    {
      id: "moveEntryToGroup",
      title: `Move ${entriesCount(marked.length)} to Group…`,
      section: "Entry",
      icon: FolderInput,
      enabled: many,
      hidden: !many,
      run: () => moveEntries(markedKeys, actions),
    },
    keysActive,
  );
  // Escape lets go of the Entries marked; Ctrl A marks every one shown.
  useShortcut(["Escape"], clearMarks, { enabled: keysActive && marks.size > 0 && state.detail !== "edit" });
  useShortcut(["Ctrl A"], () => setMarks(new Set(shown.map(entryKey))), { enabled: keysActive && shown.length > 1, inFields: false });

  const toggle = (key: string) =>
    setCollapsed((current) => {
      const next = new Set(current);
      if (next.has(key)) next.delete(key);
      else next.add(key);
      return next;
    });

  return (
    <section className="vb-list" aria-label="Entries">
      <div className="vb-list-head">
        <label className="search">
          <Search className="ico-sm" />
          <input
            ref={searchField}
            value={state.search}
            placeholder={placeholder}
            aria-label="Search Entries"
            title={SEARCH_HELP}
            onChange={(event) => actions.setSearch(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                if (state.search) actions.setSearch("");
                else event.currentTarget.blur();
              }
              if (event.key === "ArrowDown" || event.key === "ArrowUp") {
                event.preventDefault();
                move(event.key === "ArrowDown" ? "next" : "previous");
              }
            }}
          />
          {searching && query.data && !query.isPlaceholderData && (
            <span className="vb-search-count" aria-live="polite">
              {entries.length === 1 ? "1 match" : `${entries.length} matches`}
            </span>
          )}
          {state.search ? (
            <button
              type="button"
              className="vb-search-clear"
              aria-label="Clear search"
              title="Clear search"
              onClick={() => {
                actions.setSearch("");
                searchField.current?.focus();
              }}
            >
              <X />
            </button>
          ) : (
            <Kbd combo="search" />
          )}
        </label>
        <SortMenu newestFirst={isFlat(scope)} />
        <AddMenu />
      </div>
      {many ? (
        <BulkBar entries={marked} keys={markedKeys} tagging={tagging} onTagging={setTagging} onClear={clearMarks} />
      ) : (
        inBin && (
          <div className="vb-bin-head">
            <Trash2 className="ico-sm" />
            <span className="truncate">Deleted Entries stay here until the Recycle Bin is emptied.</span>
            <span className="spacer" />
            <Button
              variant="ghost"
              size="sm"
              className="text-danger"
              disabled={!binNode || (binCount === 0 && binNode.children.length === 0)}
              onClick={() => emptyRecycleBin(inBin.id, binCount, actions)}
            >
              Empty Recycle Bin…
            </Button>
          </div>
        )
      )}
      <div ref={body} className="vb-list-body" role="list">
        {groups.length === 0 ? (
          query.data && (
            <EmptyList
              searching={searching}
              onClear={() => actions.setSearch("")}
              onSearchEverywhere={
                scope.kind === "allVaults"
                  ? undefined
                  : () => actions.leave(() => showView({ scope: { kind: "allVaults" }, entry: null }))
              }
            />
          )
        ) : (
          groups.map((group) => {
            const isCollapsed = collapsed.has(group.key);
            if (group.key === FLAT) {
              return (
                <div key={group.key} role="group">
                  {group.entries.map((entry) => (
                    <EntryRow
                      key={entryKey(entry)}
                      entry={entry}
                      selected={sameEntry(selected, entry)}
                      marked={marks.has(entryKey(entry))}
                      many={many}
                      unsaved={sameEntry(withChanges, entry)}
                      onPress={(event, phase) => press(entry, event, phase)}
                      onSelect={() => select(entry)}
                      bulk={many && marks.has(entryKey(entry)) ? { entries: marked, keys: markedKeys, onTag: () => setTagging(true), onClear: clearMarks } : null}
                    />
                  ))}
                </div>
              );
            }
            return (
              <div key={group.key} role="group" aria-label={group.label}>
                <button
                  type="button"
                  className={cn("C-ghead", isCollapsed && "is-collapsed")}
                  aria-expanded={!isCollapsed}
                  onClick={() => toggle(group.key)}
                >
                  <ChevronDown className="chev" />
                  <span className="truncate">{group.label}</span>
                  <span className="count">{group.entries.length}</span>
                </button>
                {!isCollapsed &&
                  group.entries.map((entry) => (
                    <EntryRow
                      key={entryKey(entry)}
                      entry={entry}
                      selected={sameEntry(selected, entry)}
                      marked={marks.has(entryKey(entry))}
                      many={many}
                      unsaved={sameEntry(withChanges, entry)}
                      onPress={(event, phase) => press(entry, event, phase)}
                      onSelect={() => select(entry)}
                      bulk={many && marks.has(entryKey(entry)) ? { entries: marked, keys: markedKeys, onTag: () => setTagging(true), onClear: clearMarks } : null}
                    />
                  ))}
              </div>
            );
          })
        )}
      </div>
    </section>
  );
}

interface Bulk {
  entries: EntrySummary[];
  keys: EntryKey[];
  onTag: () => void;
  onClear: () => void;
}

function EntryRow({
  entry,
  selected,
  marked,
  many,
  unsaved,
  onPress,
  onSelect,
  bulk,
}: {
  entry: EntrySummary;
  selected: boolean;
  /** Marked with Ctrl or Shift + click, with others. */
  marked: boolean;
  /** Whether several Entries are marked. */
  many: boolean;
  /** Whether the editor has unsaved changes to the Entry. */
  unsaved: boolean;
  onPress: (event: MouseEvent, phase: "down" | "click") => void;
  onSelect: () => void;
  /** The marked Entries, when this row is one of them: its menu acts on them all. */
  bulk: Bulk | null;
}) {
  const { actions } = useShell();
  const colorOf = useTagColor();
  const key = { vault: entry.vault, entry: entry.id };
  const dragStart = (event: DragEvent) => {
    // Only the Vaults and UUIDs: a drop in another program gets nothing of the Vault.
    const dragged = bulk ? bulk.keys : [key];
    event.dataTransfer.setData(ENTRIES_TYPE, JSON.stringify(dragged));
    event.dataTransfer.effectAllowed = "move";
    if (!bulk) onSelect();
  };
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div
          role="listitem"
          aria-current={selected ? "true" : undefined}
          aria-selected={many ? marked : undefined}
          data-entry={entryKey(entry)}
          className={cn("C-row", selected && "is-selected", marked && many && "is-marked")}
          draggable
          onDragStart={dragStart}
          onMouseDown={(event) => onPress(event, "down")}
          onClick={(event) => onPress(event, "click")}
          onContextMenu={() => {
            if (!bulk) onSelect();
          }}
        >
          <EntryAvatar entry={entry} size={20} />
          <span className="t truncate">
            <Marked text={entry.title} positions={entry.hits?.title} />
          </span>
          {unsaved && (
            <span className="C-unsaved" role="img" aria-label="Unsaved changes" title="Unsaved changes">
              •
            </span>
          )}
          <span className="u truncate">
            {/* A username wins; without one, the label a Plugin derived ("Visa •••• 1111"). */}
            {entry.username || entry.label === null ? <Marked text={entry.username} positions={entry.hits?.username} /> : entry.label}
          </span>
          {entry.hits && entry.hits.elsewhere.length > 0 && <FoundElsewhere places={entry.hits.elsewhere} />}
          <span className="m">
            {entry.tags.slice(0, TAGS_IN_ROW).map((tag) => (
              <span key={tag} className="tag">
                <span className="dot" style={{ background: colorVar(colorOf(entry.vault, tag)) }} />
                {tag}
              </span>
            ))}
            {entry.tags.length > TAGS_IN_ROW && <span className="more">+{entry.tags.length - TAGS_IN_ROW}</span>}
            {entry.expired && <Badge tone="danger" className="vb-badge-exp">Expired</Badge>}
            {entry.attachmentCount > 0 && <Paperclip aria-label="Has attachments" />}
            {entry.hasTotp && <Timer aria-label="Has TOTP" />}
            {entry.color && <span className="dot" style={{ background: colorVar(entry.color) }} />}
          </span>
          <RowCopies entry={entry} />
        </div>
      </ContextMenuTrigger>
      {bulk ? (
        <BulkMenu bulk={bulk} />
      ) : (
        <ContextMenuContent className="min-w-[210px]">
          <ContextMenuItem icon={<User />} shortcut="copyUsername" disabled={!entry.username} onSelect={() => void copyField(entry.vault, entry.id, { kind: "username" }, "Username")}>
            Copy username
          </ContextMenuItem>
          <ContextMenuItem icon={<KeyRound />} shortcut="copyPassword" disabled={!entry.hasPassword} onSelect={() => void copyField(entry.vault, entry.id, { kind: "password" }, "Password")}>
            Copy password
          </ContextMenuItem>
          <ContextMenuItem icon={<Timer />} shortcut="copyTotp" disabled={!entry.hasTotp} onSelect={() => void copyField(entry.vault, entry.id, { kind: "totp" }, "TOTP code")}>
            Copy TOTP code
          </ContextMenuItem>
          <ContextMenuItem icon={<Copy />} disabled={!entry.url} onSelect={() => void copyField(entry.vault, entry.id, { kind: "url" }, "URL")}>
            Copy URL
          </ContextMenuItem>
          <ContextMenuItem icon={<ExternalLink />} disabled={!entry.url} onSelect={() => openUrl(entry.vault, entry.id)}>
            Open URL
          </ContextMenuItem>
          <ContextMenuSeparator />
          <EntryManageItems
            menu={CONTEXT_MENU}
            entry={{ vault: entry.vault, id: entry.id, title: entry.title, color: entry.color, inRecycleBin: entry.inRecycleBin }}
            onEdit={() => {
              onSelect();
              actions.editEntry();
            }}
            onHistory={() => {
              onSelect();
              openHistory(actions);
            }}
          />
          <ContextMenuSeparator />
          <ContextMenuItem icon={<Trash2 />} shortcut="deleteEntry" danger onSelect={() => void deleteEntry(entry.vault, entry.id, actions)}>
            {entry.inRecycleBin ? "Delete for good…" : "Delete"}
          </ContextMenuItem>
        </ContextMenuContent>
      )}
    </ContextMenu>
  );
}

/** The copy buttons a row shows while hovered: username, password and TOTP code, through
 * keefast's clipboard as everywhere. Pressing one neither selects the row, marks it nor starts
 * dragging it. */
function RowCopies({ entry }: { entry: EntrySummary }) {
  const copies = [
    { kind: "username", what: "Username", icon: User, shown: entry.username !== "" },
    { kind: "password", what: "Password", icon: KeyRound, shown: entry.hasPassword },
    { kind: "totp", what: "TOTP code", icon: Timer, shown: entry.hasTotp },
  ] as const;
  return (
    <span className="C-copies">
      {copies.map(
        ({ kind, what, icon: Icon, shown }) =>
          shown && (
            <button
              key={kind}
              type="button"
              className="btn ghost sm icon"
              aria-label={`Copy ${what.toLowerCase()} of ${entry.title}`}
              title={`Copy ${what.toLowerCase()}`}
              draggable={false}
              onMouseDown={(event) => event.stopPropagation()}
              onDragStart={(event) => {
                event.preventDefault();
                event.stopPropagation();
              }}
              onClick={(event) => {
                event.stopPropagation();
                void copyField(entry.vault, entry.id, { kind }, what);
              }}
              onDoubleClick={(event) => event.stopPropagation()}
            >
              <Icon />
            </button>
          ),
      )}
    </span>
  );
}

/** The right-click menu of a marked row: what the bulk bar does, for every marked Entry. */
function BulkMenu({ bulk }: { bulk: Bulk }) {
  const { actions } = useShell();
  const count = entriesCount(bulk.entries.length);
  const binned = bulk.entries.filter((entry) => entry.inRecycleBin).length;
  return (
    <ContextMenuContent className="min-w-[210px]">
      {binned > 0 && (
        <ContextMenuItem icon={<ArchiveRestore />} disabled={binned < bulk.entries.length} onSelect={() => restoreEntries(bulk.keys, actions)}>
          Restore {count}
        </ContextMenuItem>
      )}
      <ContextMenuItem icon={<FolderInput />} disabled={new Set(bulk.keys.map((key) => key.vault)).size > 1} onSelect={() => moveEntries(bulk.keys, actions)}>
        Move {count} to Group…
      </ContextMenuItem>
      <ContextMenuItem icon={<Tag />} onSelect={bulk.onTag}>
        Add a tag…
      </ContextMenuItem>
      <ContextMenuSub>
        <ContextMenuSubTrigger icon={<Palette />}>Set Colour</ContextMenuSubTrigger>
        <ContextMenuSubContent className="w-[160px]">
          <ColorItems menu={CONTEXT_MENU} onPick={(color) => colorEntries(bulk.keys, color, actions)} />
        </ContextMenuSubContent>
      </ContextMenuSub>
      <ContextMenuSeparator />
      <ContextMenuItem icon={<X />} shortcut="Escape" onSelect={bulk.onClear}>
        Clear selection
      </ContextMenuItem>
      <ContextMenuItem icon={<Trash2 />} shortcut="deleteEntry" danger onSelect={() => deleteEntries(bulk.keys, actions)}>
        Delete {count}
      </ContextMenuItem>
    </ContextMenuContent>
  );
}

/** Over the list while several Entries are marked: how many, and what to do with them all. */
function BulkBar({
  entries,
  keys,
  tagging,
  onTagging,
  onClear,
}: {
  entries: EntrySummary[];
  keys: EntryKey[];
  tagging: boolean;
  onTagging: (open: boolean) => void;
  onClear: () => void;
}) {
  const { actions } = useShell();
  const [tag, setTag] = useState("");
  const oneVault = new Set(keys.map((key) => key.vault)).size === 1;
  const allBinned = entries.every((entry) => entry.inRecycleBin);
  const addTag = () => {
    tagEntries(keys, tag, actions);
    setTag("");
    onTagging(false);
  };
  return (
    <div className="vb-bulk" role="toolbar" aria-label="Selected Entries">
      <span className="count">{entries.length} selected</span>
      <span className="spacer" />
      {allBinned && (
        <Tooltip content="Restore">
          <button type="button" className="btn ghost sm icon" aria-label={`Restore ${entriesCount(entries.length)}`} onClick={() => restoreEntries(keys, actions)}>
            <ArchiveRestore />
          </button>
        </Tooltip>
      )}
      <Tooltip content={oneVault ? "Move to Group…" : "Entries move within their own Vault"}>
        <button type="button" className="btn ghost sm icon" aria-label="Move to Group…" disabled={!oneVault} onClick={() => moveEntries(keys, actions)}>
          <FolderInput />
        </button>
      </Tooltip>
      <Popover open={tagging} onOpenChange={onTagging}>
        <Tooltip content="Add a tag">
          <PopoverTrigger asChild>
            <button type="button" className="btn ghost sm icon" aria-label="Add a tag">
              <Tag />
            </button>
          </PopoverTrigger>
        </Tooltip>
        <PopoverContent align="end" className="vb-bulk-tag">
          <label className="input">
            <input
              autoFocus
              aria-label={`Tag for ${entriesCount(entries.length)}`}
              placeholder="Tag"
              value={tag}
              spellCheck={false}
              autoComplete="off"
              onChange={(event) => setTag(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  addTag();
                }
              }}
            />
          </label>
          <Button size="sm" variant="primary" disabled={!tag.trim()} onClick={addTag}>
            Add
          </Button>
        </PopoverContent>
      </Popover>
      <Menu>
        <Tooltip content="Set Colour">
          <MenuTrigger asChild>
            <button type="button" className="btn ghost sm icon" aria-label="Set Colour">
              <Palette />
            </button>
          </MenuTrigger>
        </Tooltip>
        <MenuContent align="end" className="w-[160px]">
          <ColorItems menu={DROPDOWN_MENU} onPick={(color) => colorEntries(keys, color, actions)} />
        </MenuContent>
      </Menu>
      <Tooltip content={allBinned ? "Delete for good…" : "Delete"} shortcut="deleteEntry">
        <button type="button" className="btn ghost sm icon text-danger" aria-label={`Delete ${entriesCount(entries.length)}`} onClick={() => deleteEntries(keys, actions)}>
          <Trash2 />
        </button>
      </Tooltip>
      <span className="vdivider mx-0.5 h-4 self-center" />
      <Tooltip content="Clear selection" shortcut="Escape">
        <button type="button" className="btn ghost sm icon" aria-label="Clear selection" onClick={onClear}>
          <X />
        </button>
      </Tooltip>
    </div>
  );
}

/** An Entry's picture on a tile: its favicon, custom icon or standard icon. */
export function EntryAvatar({ entry, size }: { entry: Pick<EntrySummary, "icon" | "faviconUrl">; size: number }) {
  const image = entry.faviconUrl !== null || entry.icon.kind === "custom";
  const radius = size >= 40 ? 12 : size >= 24 ? 7 : 5;
  return (
    <span className={cn("vb-avatar", image && "is-image")} style={{ width: size, height: size, borderRadius: radius }}>
      <EntryIcon icon={entry.icon} faviconUrl={entry.faviconUrl} size={image ? size : Math.round(size * 0.6)} />
    </span>
  );
}

/** `text` with the characters the search matched (`positions`, in UTF-16 units) marked. */
function Marked({ text, positions }: { text: string; positions: readonly number[] | undefined }) {
  if (!positions?.length) return <>{text}</>;
  return (
    <>
      {highlightRuns(text, positions).map((run, index) =>
        run.matched ? (
          <mark key={index} className="vb-hl">
            {run.text}
          </mark>
        ) : (
          <span key={index}>{run.text}</span>
        ),
      )}
    </>
  );
}

/** Where a search found a word, named: never what the place holds. */
export function foundInLabel(found: FoundIn): string {
  switch (found.kind) {
    case "url":
      return "URL";
    case "additionalUrl":
      return "Other URL";
    case "notes":
      return "Notes";
    case "tag":
      return `Tag ${found.name}`;
    case "customField":
      return found.name;
    case "group":
      return `Group ${found.name}`;
    case "attachment":
      return found.name;
  }
}

/** A cue on a row a search found by what the row doesn't show: the URL, the notes, a tag… */
function FoundElsewhere({ places }: { places: readonly FoundIn[] }) {
  const labels = places.map(foundInLabel);
  const all = `Found in ${labels.join(", ")}`;
  return (
    <span className="vb-found" title={all} aria-label={all}>
      <Search />
      <span className="truncate">{labels[0]}</span>
      {labels.length > 1 && <span className="more">+{labels.length - 1}</span>}
    </span>
  );
}

/** The search field's placeholder: what it searches. */
function searchPlaceholder(scope: Scope, vaults: readonly { id: VaultId; name: string }[] | undefined, groups: Parameters<typeof findGroup>[0] | undefined): string {
  const vaultName = (id: VaultId) => vaults?.find((vault) => vault.id === id)?.name ?? "Vault";
  switch (scope.kind) {
    case "allVaults":
      return "Search all Vaults";
    case "vault":
      return `Search ${vaultName(scope.vault)}`;
    case "group": {
      const group = groups ? findGroup(groups, scope.group) : null;
      return `Search ${group?.name ?? "this Group"}`;
    }
    case "smartList":
      return `Search ${vaultName(scope.vault)}`;
    case "tag":
      return `Search tag ${scope.tag}`;
    case "color":
      return `Search ${scope.color} Entries`;
  }
}

function EmptyList({ searching, onClear, onSearchEverywhere }: { searching: boolean; onClear: () => void; onSearchEverywhere?: () => void }) {
  if (searching) {
    return (
      <div className="vb-empty">
        <SearchX />
        <p>No Entries match the search</p>
        <div className="hstack gap-2">
          <Button size="sm" onClick={onClear} shortcut="Escape">
            Clear search
          </Button>
          {onSearchEverywhere && (
            <Button size="sm" variant="primary" onClick={onSearchEverywhere}>
              Search across all Vaults
            </Button>
          )}
        </div>
      </div>
    );
  }
  return (
    <div className="vb-empty">
      <KeyRound />
      <p>No Entries</p>
    </div>
  );
}

/** The sort, which way round, and whether under Group headings; Recently modified is always
 * newest first and flat. */
function SortMenu({ newestFirst }: { newestFirst: boolean }) {
  const { state, actions } = useShell();
  if (newestFirst) {
    return (
      <Tooltip content="Newest first">
        <button type="button" className="btn ghost sm icon" aria-label="Sorted newest first" disabled>
          <ArrowUpDown />
        </button>
      </Tooltip>
    );
  }
  /** Which way a sort goes: text A to Z, dates newest first, unless reversed. */
  const direction = (sort: SortOrder) => {
    const dates = sort === "modified" || sort === "created";
    return dates !== state.reversed ? <ArrowDown /> : <ArrowUp />;
  };
  const dates = state.sort === "modified" || state.sort === "created";
  return (
    <Menu>
      <Tooltip content="Sort">
        <MenuTrigger asChild>
          <button type="button" className="btn ghost sm icon" aria-label="Sort Entries">
            <ArrowUpDown />
          </button>
        </MenuTrigger>
      </Tooltip>
      <MenuContent align="end">
        <MenuLabel>Sort by</MenuLabel>
        {SORTS.map((sort) => (
          <MenuItem key={sort.value} icon={direction(sort.value)} onSelect={() => actions.setOrder({ sort: sort.value })}>
            {sort.label}
            {state.sort === sort.value && <span className="sub">✓</span>}
          </MenuItem>
        ))}
        <MenuSeparator />
        <MenuItem icon={state.reversed ? <ArrowUp /> : <ArrowDown />} onSelect={() => actions.setOrder({ reversed: !state.reversed })}>
          {dates ? (state.reversed ? "Newest first" : "Oldest first") : state.reversed ? "A to Z" : "Z to A"}
        </MenuItem>
        <MenuItem icon={<FolderTree />} onSelect={() => actions.setOrder({ grouped: !state.grouped })}>
          Under Group headings
          {state.grouped && <span className="sub">✓</span>}
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}

function AddMenu() {
  const { actions } = useShell();
  const view = useView();
  const newGroup = async () => {
    if (!view) return;
    try {
      const target: { vault: VaultId; group: GroupId } | null = await api.groupForNewItems(view.scope);
      if (!target) return void toast("Pick a Vault first.", { icon: "info" });
      const group = await api.createGroup(target.vault, target.group, "New Group");
      actions.renameGroup(`${target.vault}:${group}`);
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  return (
    <Menu>
      <Tooltip content="New">
        <MenuTrigger asChild>
          <button type="button" className="btn ghost sm icon" aria-label="New">
            <Plus />
          </button>
        </MenuTrigger>
      </Tooltip>
      <MenuContent align="end">
        <MenuItem icon={<SquarePen />} shortcut="newEntry" onSelect={() => void startNewEntry(view, actions)}>
          New Entry
        </MenuItem>
        <MenuItem icon={<FolderPlus />} onSelect={() => void newGroup()}>
          New Group
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}
