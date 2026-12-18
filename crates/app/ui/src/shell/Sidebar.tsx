// Vault browser C's sidebar: the Vault switcher, the shown Vault's Entries and Vault settings, its
// Groups, tags and colours, the other Vaults, the Recycle Bin, and the footer's Open / New, commands, settings
// and lock.

import { type DragEvent, type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  Check, ChevronRight, ChevronsUpDown, ChevronUp, CircleHelp, Ellipsis, EyeOff, FolderOpen, LayoutGrid, LayoutList, Lock,
  MousePointerClick, Plus, Save, Settings, Settings2, SlidersHorizontal, Trash2, X,
} from "lucide-react";

import { api, errorMessage } from "@/api";
import type { AppSettings, Color, EntrySummary, GroupId, GroupNode, Scope, VaultSummary } from "@/bindings";
import { keys, useAgentSettings, useEntries, useGroups, useSettings, useWorkspace } from "@/api/queries";
import {
  ColorDot, colorVar, ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuLabel, ContextMenuSeparator,
  ContextMenuTrigger, GroupIcon, Menu, MenuContent, MenuItem, MenuLabel, MenuSeparator, MenuTrigger, toast, Tooltip,
} from "@/kit";
import { cn } from "@/lib/utils";
import { deleteGroup } from "@/screens/dialogs/DeleteDialog";
import { GroupContextMenu, newSubgroup, useDeleteGroupCommand, useRenameGroupCommand } from "@/screens/dialogs/GroupActions";
import { deleteEntries, emptyRecycleBin, moveEntriesTo } from "@/screens/vault-browser/actions";
import { draggedEntries, draggedGroup, ENTRIES_TYPE, GROUP_TYPE } from "@/screens/vault-browser/selection";

import { useAppCommand } from "./commands";
import { useCurrentVault, useKeysActive } from "./hooks";
import { SMART_LISTS } from "./smartLists";
import { automaticTagColor, chosenTagColor, tagColor } from "./tagColors";
import { useShell } from "./state";
import { sameScope, useShowScope, useView } from "./view";
import { VaultMark } from "./VaultMark";
import { storageLine, vaultIcon, vaultStatus } from "./vaultStatus";

export const COLORS: readonly Color[] = ["red", "orange", "yellow", "green", "blue", "violet"];
export const COLOR_NAMES: Record<Color, string> = {
  red: "Red", orange: "Orange", yellow: "Yellow", green: "Green", blue: "Blue", violet: "Violet",
};

/** How many tags show before "n more". */
const TAGS_SHOWN = 6;

export function Sidebar() {
  const vault = useCurrentVault();
  useDeleteGroupCommand();
  useRenameGroupCommand();
  return (
    <aside className="vb-side" aria-label="Vaults">
      <div className="pt-1">{vault && <VaultSwitcher current={vault} />}</div>
      <div className="vb-side-scroll pt-1.5">
        {vault?.state === "unlocked" ? (
          <OpenVaultNav vault={vault} />
        ) : (
          <div className="nav-section">
            <div className="nav-item is-selected">
              <Lock /> <span>Locked</span>
            </div>
          </div>
        )}
        <OtherVaults current={vault} />
      </div>
      {vault?.state === "unlocked" && vault.recycleBin && <RecycleBin vault={vault} bin={vault.recycleBin} />}
      <SideFoot />
    </aside>
  );
}

function NavItem({
  scope,
  icon,
  label,
  count,
  depth = 0,
  inset = 8,
  className,
  extra,
  onDragStart,
  ariaLabel,
}: {
  scope: Scope;
  icon: React.ReactNode;
  label: React.ReactNode;
  count?: number | string | null;
  depth?: number;
  /** The left padding before the indent, in px. */
  inset?: number;
  className?: string;
  extra?: React.ReactNode;
  /** Makes the row draggable. */
  onDragStart?: (event: DragEvent) => void;
  ariaLabel?: string;
}) {
  const view = useView();
  const showScope = useShowScope();
  const { state, actions } = useShell();
  // A settings page shows nothing of the scope, so no row is the one shown.
  const selected = view && state.page.kind === "browser" ? sameScope(view.scope, scope) : false;
  return (
    <button
      type="button"
      className={cn("nav-item w-full text-left", selected && "is-selected", className)}
      style={{ paddingLeft: inset + depth * 16 }}
      aria-current={selected ? "page" : undefined}
      aria-label={ariaLabel}
      draggable={onDragStart ? true : undefined}
      onDragStart={onDragStart}
      onClick={() =>
        actions.leave(() => {
          actions.showBrowser();
          showScope(scope);
        })
      }
    >
      {icon}
      <span className="truncate">{label}</span>
      {extra}
      {count !== undefined && count !== null && count !== "" && <span className="count">{count}</span>}
    </button>
  );
}

function VaultSwitcher({ current }: { current: VaultSummary }) {
  const snapshot = useWorkspace().data;
  const showScope = useShowScope();
  const { actions } = useShell();
  const show = (scope: Scope) =>
    actions.leave(() => {
      actions.showBrowser();
      showScope(scope);
    });
  return (
    <Menu>
      <MenuTrigger asChild>
        <button type="button" className="C-switch" aria-label={`Vault: ${current.name}`}>
          <span className="vb-vault-ico">
            <VaultMark vault={current} />
          </span>
          <span className="vstack min-w-0 gap-0">
            <span className="name truncate">{current.name}</span>
            <span className="file truncate">{storageLine(current)}</span>
          </span>
          <ChevronsUpDown />
        </button>
      </MenuTrigger>
      <MenuContent align="start" className="w-[240px]">
        <MenuLabel>Open Vaults</MenuLabel>
        {snapshot?.vaults.map((vault) => (
          <MenuItem key={vault.id} icon={<VaultMark vault={vault} />} onSelect={() => show({ kind: "vault", vault: vault.id })}>
            <span className={cn("truncate", vault.state === "locked" && "text-fg-1")}>{vault.name}</span>
            <span className="sub">{vaultStatus(vault).short}</span>
            {vault.id === current.id && <Check className="vb-menu-check" />}
          </MenuItem>
        ))}
        <MenuSeparator />
        <MenuItem icon={<LayoutGrid />} onSelect={() => show({ kind: "allVaults" })}>
          All Entries across Vaults
        </MenuItem>
        <MenuItem icon={<FolderOpen />} shortcut="openVault" onSelect={() => actions.showOpenVault()}>
          Open Vault file…
        </MenuItem>
        <MenuItem icon={<Plus />} onSelect={() => actions.showOpenVault("new")}>
          New Vault…
        </MenuItem>
        <MenuSeparator />
        <MenuItem icon={<Settings2 />} disabled={current.state !== "unlocked"} onSelect={() => actions.openVaultSettings(current.id)}>
          Vault Settings
        </MenuItem>
        <MenuItem icon={<Lock />} shortcut="lockAll" onSelect={() => void api.lockAll().catch(showError)}>
          Lock all Vaults
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}

function OpenVaultNav({ vault }: { vault: VaultSummary }) {
  const groups = useGroups(vault.id).data;
  // Every open Vault's Entries: a tag or a colour lists them across Vaults, so its count does too
  // (before, a tag counted only this Vault's, and its list showed more).
  const entries = useEntries({ scope: { kind: "allVaults" }, search: "", sort: "title", reversed: false }).data;
  const bin = groups ? findGroup(groups, (group) => group.isRecycleBin) : null;
  const allCount = groups ? groups.totalEntries - (bin?.totalEntries ?? 0) : null;
  const tagCounts = useMemo(() => countTags(entries ?? [], vault.id), [entries, vault.id]);
  const colorCounts = useMemo(() => countColors(entries ?? []), [entries]);
  const [collapsed, setCollapsed] = useCollapsedGroups();
  const [allTags, setAllTags] = useState(false);
  const tags = allTags ? tagCounts : tagCounts.slice(0, TAGS_SHOWN);

  return (
    <>
      <div className="nav-section">
        <NavItem scope={{ kind: "vault", vault: vault.id }} icon={<LayoutList />} label="All Entries" count={allCount} />
        {SMART_LISTS.map(({ list, label, icon: Icon, count }) => (
          <NavItem
            key={list}
            scope={{ kind: "smartList", vault: vault.id, list }}
            icon={<Icon />}
            label={label}
            count={vault.smartLists[count] || ""}
          />
        ))}
        <VaultSettingsItem vault={vault} />
      </div>
      <div className="nav-section">
        {groups ? (
          <GroupDrop vault={vault.id} group={groups}>
            <div className="nav-head">
              Groups
              <NewGroupButton vault={vault.id} parent={groups.id} />
            </div>
          </GroupDrop>
        ) : (
          <div className="nav-head">Groups</div>
        )}
        <div className="vb-tree" role="tree" aria-label="Groups">
          {groups && <GroupTree vault={vault.id} group={groups} depth={0} collapsed={collapsed} setCollapsed={setCollapsed} />}
        </div>
      </div>
      {tagCounts.length > 0 && (
        <div className="nav-section">
          <div className="nav-head">Tags</div>
          {tags.map(([tag, count]) => (
            <TagItem key={tag} vault={vault} tag={tag} count={count} />
          ))}
          {tagCounts.length > TAGS_SHOWN && (
            <button type="button" className="nav-item vb-more w-full text-left" onClick={() => setAllTags(!allTags)}>
              {allTags ? <ChevronUp /> : <Ellipsis />}
              <span>{allTags ? "Show fewer" : `${tagCounts.length - TAGS_SHOWN} more`}</span>
            </button>
          )}
        </div>
      )}
      <ColorSection counts={colorCounts} />
    </>
  );
}

/** The row that opens the Vault's own settings, selected while they show. */
function VaultSettingsItem({ vault }: { vault: VaultSummary }) {
  const { state, actions } = useShell();
  const selected = state.page.kind === "vaultSettings" && state.page.vault === vault.id;
  return (
    <button
      type="button"
      className={cn("nav-item w-full text-left", selected && "is-selected")}
      aria-current={selected ? "page" : undefined}
      onClick={() => actions.openVaultSettings(vault.id)}
    >
      <SlidersHorizontal />
      <span className="truncate">Vault settings</span>
    </button>
  );
}

/** A tag in the sidebar, in its colour; right-click to choose the colour, kept in the Vault. */
function TagItem({ vault, tag, count }: { vault: VaultSummary; tag: string; count: number }) {
  const chosen = chosenTagColor(vault, tag);
  const choose = (color: Color | null) => void api.setTagColor(vault.id, tag, color).catch(showError);
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div>
          <NavItem
            scope={{ kind: "tag", tag }}
            icon={<span className="dot vb-tag-dot" style={{ background: colorVar(tagColor(vault, tag)) }} />}
            label={tag}
            count={count}
          />
        </div>
      </ContextMenuTrigger>
      <ContextMenuContent className="w-[200px]">
        <ContextMenuLabel>Colour of {tag}</ContextMenuLabel>
        {COLORS.map((color) => (
          <ContextMenuItem
            key={color}
            icon={<ColorDot color={color} />}
            trailing={chosen === color && <Check className="vb-menu-check" />}
            onSelect={() => choose(color)}
          >
            {COLOR_NAMES[color]}
          </ContextMenuItem>
        ))}
        <ContextMenuSeparator />
        <ContextMenuItem
          icon={<ColorDot color={automaticTagColor(tag)} />}
          trailing={chosen === null && <Check className="vb-menu-check" />}
          onSelect={() => choose(null)}
        >
          Automatic
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}

/** The Groups collapsed in the sidebar, kept on this machine (`AppSettings.collapsedGroups`), and
 * a setter that shows the change at once. */
function useCollapsedGroups(): [ReadonlySet<GroupId>, (group: GroupId, collapsed: boolean) => void] {
  const client = useQueryClient();
  const saved = useSettings().data?.collapsedGroups;
  const collapsed = useMemo(() => new Set(saved ?? []), [saved]);
  const set = (group: GroupId, value: boolean) => {
    // A refetch already under way (after an autosave, say) would bring back the old list.
    void client.cancelQueries({ queryKey: keys.settings });
    client.setQueryData<AppSettings>(
      keys.settings,
      (settings) =>
        settings && {
          ...settings,
          collapsedGroups: value
            ? [...settings.collapsedGroups.filter((id) => id !== group), group]
            : settings.collapsedGroups.filter((id) => id !== group),
        },
    );
    api
      .setGroupCollapsed(group, value)
      .then(() => client.invalidateQueries({ queryKey: keys.settings }))
      .catch(showError);
  };
  return [collapsed, set];
}

/** The tags of `vault`'s Entries, each counted as its Tag scope lists it: the Entries outside the
 * Recycle Bin of every open Vault. */
export function countTags(entries: readonly EntrySummary[], vault: number): [string, number][] {
  const live = entries.filter((entry) => !entry.inRecycleBin);
  const own = new Set(live.filter((entry) => entry.vault === vault).flatMap((entry) => entry.tags));
  const counts = new Map<string, number>();
  live.forEach((entry) => entry.tags.forEach((tag) => own.has(tag) && counts.set(tag, (counts.get(tag) ?? 0) + 1)));
  return [...counts].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
}

/** How many Entries each colour lists, as the Colour scope does: outside the Recycle Bin, in
 * every open Vault. */
export function countColors(entries: readonly EntrySummary[]): Partial<Record<Color, number>> {
  const counts: Partial<Record<Color, number>> = {};
  entries.forEach((entry) => {
    if (entry.color && !entry.inRecycleBin) counts[entry.color] = (counts[entry.color] ?? 0) + 1;
  });
  return counts;
}

function GroupTree({
  vault,
  group,
  depth,
  collapsed,
  setCollapsed,
}: {
  vault: number;
  group: GroupNode;
  depth: number;
  collapsed: ReadonlySet<GroupId>;
  setCollapsed: (group: GroupId, collapsed: boolean) => void;
}) {
  const { state } = useShell();
  return (
    <>
      {group.children
        .filter((child) => !child.isRecycleBin)
        .map((child) => {
          const parent = child.children.some((grandchild) => !grandchild.isRecycleBin);
          // A Group being renamed shows, even under a collapsed one (a new subgroup).
          const renamingBelow =
            state.renamingGroup !== null &&
            findGroup(child, (inner) => inner !== child && `${vault}:${inner.id}` === state.renamingGroup) !== null;
          const open = parent && (!collapsed.has(child.id) || renamingBelow);
          return (
            <div key={child.id} role="treeitem" aria-expanded={parent ? open : undefined} aria-label={child.name}>
              <GroupItem
                vault={vault}
                group={child}
                depth={depth}
                twisty={
                  parent ? (
                    <button
                      type="button"
                      className={cn("vb-twisty", open && "is-open")}
                      style={{ left: 2 + depth * 16 }}
                      aria-label={open ? `Collapse ${child.name}` : `Expand ${child.name}`}
                      onClick={() => setCollapsed(child.id, open)}
                    >
                      <ChevronRight />
                    </button>
                  ) : null
                }
              />
              {open && (
                <div role="group">
                  <GroupTree vault={vault} group={child} depth={depth + 1} collapsed={collapsed} setCollapsed={setCollapsed} />
                </div>
              )}
            </div>
          );
        })}
    </>
  );
}

/** Takes Entries dropped on a Group, to move them into it, and Groups, to move them under it. */
function GroupDrop({ vault, group, children }: { vault: number; group: GroupNode; children: ReactNode }) {
  const { actions } = useShell();
  const [over, setOver] = useState(false);
  const accepts = (event: DragEvent) => event.dataTransfer.types.includes(ENTRIES_TYPE) || event.dataTransfer.types.includes(GROUP_TYPE);
  return (
    <div
      className={cn("vb-drop", over && "is-drop")}
      onDragOver={(event) => {
        if (!accepts(event)) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "move";
        setOver(true);
      }}
      onDragLeave={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOver(false);
      }}
      onDrop={(event) => {
        setOver(false);
        if (!accepts(event)) return;
        event.preventDefault();
        const entries = draggedEntries(event.dataTransfer.getData(ENTRIES_TYPE));
        if (entries.length) return dropEntries(entries, vault, group, actions);
        const moving = draggedGroup(event.dataTransfer.getData(GROUP_TYPE));
        if (moving) dropGroup(moving, vault, group);
      }}
    >
      {children}
    </div>
  );
}

function dropEntries(entries: { vault: number; entry: string }[], vault: number, group: GroupNode, actions: ReturnType<typeof useShell>["actions"]) {
  const own = entries.filter((entry) => entry.vault === vault);
  if (own.length === 0) return void toast("Entries move within their own Vault.", { icon: "info" });
  moveEntriesTo(own, vault, group.id, group.name, actions);
}

function dropGroup(moving: { vault: number; group: string }, vault: number, to: GroupNode) {
  if (moving.vault !== vault) return void toast("Groups move within their own Vault.", { icon: "info" });
  if (moving.group === to.id || to.children.some((child) => child.id === moving.group)) return;
  api
    .moveGroup(vault, moving.group, to.id)
    .then(() => toast(<>Moved the Group to <b>{to.name}</b></>, { icon: FolderOpen }))
    .catch(showError);
}

function GroupItem({ vault, group, depth, twisty }: { vault: number; group: GroupNode; depth: number; twisty: ReactNode }) {
  const { state, actions } = useShell();
  const hiddenFromAgents = useAgentSettings(vault).data?.hiddenGroups.includes(group.id) ?? false;
  const renaming = state.renamingGroup === `${vault}:${group.id}`;
  // Room on the left for the twisty, whether or not this Group has one.
  const inset = 22;
  if (renaming) {
    return (
      <div className="nav-item is-selected" style={{ paddingLeft: inset + depth * 16 }}>
        <GroupIcon icon={group.icon} />
        <RenameField
          initial={group.name}
          onDone={(name) => {
            actions.renameGroup(null);
            if (name && name !== group.name) void api.renameGroup(vault, group.id, name).catch(showError);
          }}
        />
      </div>
    );
  }
  const mark = group.isBrowserGroup ? (
    <Tooltip content="Browser group: sign-ins captured by the Companion extension are saved here">
      <span className="vb-bmark">
        <MousePointerClick />
      </span>
    </Tooltip>
  ) : null;
  const hiddenMark = hiddenFromAgents ? (
    <Tooltip content="Hidden from Agents: no Agent or Gateway pairing reaches this Group or anything in it">
      <span className="vb-bmark is-hidden" aria-label="Hidden from Agents">
        <EyeOff />
      </span>
    </Tooltip>
  ) : null;
  return (
    <GroupDrop vault={vault} group={group}>
      <GroupContextMenu vault={vault} group={group}>
        <div className="vb-tree-row" onDoubleClick={() => actions.renameGroup(`${vault}:${group.id}`)}>
          <NavItem
            scope={{ kind: "group", vault, group: group.id }}
            icon={<GroupIcon icon={group.icon} />}
            label={group.name}
            count={group.totalEntries || ""}
            depth={depth}
            inset={inset}
            extra={
              mark || hiddenMark ? (
                <>
                  {mark}
                  {hiddenMark}
                </>
              ) : null
            }
            onDragStart={(event) => {
              // Only the Vault and the UUID: nothing of the Vault reaches another program.
              event.dataTransfer.setData(GROUP_TYPE, JSON.stringify({ vault, group: group.id }));
              event.dataTransfer.effectAllowed = "move";
            }}
          />
          {twisty}
        </div>
      </GroupContextMenu>
    </GroupDrop>
  );
}

function RenameField({ initial, onDone }: { initial: string; onDone: (name: string | null) => void }) {
  const [name, setName] = useState(initial);
  const field = useRef<HTMLInputElement>(null);
  const done = useRef(false);
  const finish = (value: string | null) => {
    if (done.current) return;
    done.current = true;
    onDone(value);
  };
  useEffect(() => field.current?.select(), []);
  return (
    <input
      ref={field}
      className="vb-rename"
      aria-label="Group name"
      value={name}
      onChange={(event) => setName(event.target.value)}
      onBlur={() => finish(name.trim())}
      onKeyDown={(event) => {
        if (event.key === "Enter") finish(name.trim());
        if (event.key === "Escape") finish(null);
      }}
    />
  );
}

function NewGroupButton({ vault, parent }: { vault: number; parent: string }) {
  const { actions } = useShell();
  return (
    <Tooltip content="New Group">
      <button
        type="button"
        className="btn ghost sm icon !h-5 !w-5"
        aria-label="New Group"
        onClick={() => void newSubgroup(vault, parent, actions)}
      >
        <Plus />
      </button>
    </Tooltip>
  );
}

function ColorSection({ counts }: { counts: Partial<Record<Color, number>> }) {
  const view = useView();
  const showScope = useShowScope();
  const { actions } = useShell();
  return (
    <div className="nav-section">
      <div className="nav-head min-h-[30px] pr-0">
        Colours
        <div className="vb-colors ml-auto p-0">
          {COLORS.map((color) => {
            const scope: Scope = { kind: "color", color };
            const selected = view ? sameScope(view.scope, scope) : false;
            const count = counts[color] ?? 0;
            return (
              <Tooltip key={color} content={`${COLOR_NAMES[color]} · ${count === 1 ? "1 Entry" : `${count} Entries`}`}>
                <button
                  type="button"
                  className={cn("vb-color p-0", selected && "is-selected", count === 0 && "is-empty")}
                  aria-label={`${COLOR_NAMES[color]} Entries, ${count}`}
                  aria-pressed={selected}
                  onClick={() =>
                    actions.leave(() => {
                      actions.showBrowser();
                      showScope(scope);
                    })
                  }
                >
                  <span className="dot" style={{ background: colorVar(color) }} />
                </button>
              </Tooltip>
            );
          })}
        </div>
      </div>
    </div>
  );
}

function OtherVaults({ current }: { current: VaultSummary | undefined }) {
  const snapshot = useWorkspace().data;
  const others = (snapshot?.vaults ?? []).filter((vault) => vault.id !== current?.id);
  if (others.length === 0) return null;
  return (
    <div className="nav-section">
      <div className="nav-head">Other Vaults</div>
      {others.map((vault) => {
        const Icon = vaultIcon(vault);
        const status = vaultStatus(vault);
        return (
          <OtherVaultMenu key={vault.id} vault={vault}>
            <NavItem
              scope={{ kind: "vault", vault: vault.id }}
              className={cn("vb-nav-vault", vault.state === "locked" && "vb-nav-locked")}
              icon={
                <span className="vb-vault-ico">
                  <Icon />
                </span>
              }
              label={vault.name}
              extra={
                <span className="vb-sync">
                  {vault.state !== "locked" && <span className={cn("status-dot", dotClass(status.tone))} />}
                  {status.short}
                </span>
              }
            />
          </OtherVaultMenu>
        );
      })}
    </div>
  );
}

/** Right-click on another Vault: save or lock it, or close it, which forgets it until it is
 * opened again (unsaved changes are asked about first, as for a lock). */
function OtherVaultMenu({ vault, children }: { vault: VaultSummary; children: ReactNode }) {
  const unlocked = vault.state === "unlocked";
  return (
    <ContextMenu>
      <ContextMenuTrigger asChild>
        <div>{children}</div>
      </ContextMenuTrigger>
      <ContextMenuContent className="w-[200px]">
        <ContextMenuLabel>{vault.name}</ContextMenuLabel>
        {unlocked && (
          <ContextMenuItem icon={<Save />} disabled={!vault.unsavedChanges && !vault.saveFailed} onSelect={() => void api.saveVault(vault.id).catch(showError)}>
            Save Vault
          </ContextMenuItem>
        )}
        {unlocked && (
          <ContextMenuItem icon={<Lock />} onSelect={() => void api.lockVault(vault.id).catch(showError)}>
            Lock Vault
          </ContextMenuItem>
        )}
        <ContextMenuSeparator />
        <ContextMenuItem icon={<X />} onSelect={() => void api.closeVault(vault.id).catch(showError)}>
          Close Vault
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}

/** The Recycle Bin's row: right-click to empty it; drop Entries or a Group on it to delete them. */
function RecycleBin({ vault, bin }: { vault: VaultSummary; bin: string }) {
  const { actions } = useShell();
  const scope = useView()?.scope;
  const groups = useGroups(vault.id).data;
  const node = groups ? findGroup(groups, (group) => group.id === bin) : null;
  const empty = !node || (node.totalEntries === 0 && node.children.length === 0);
  useAppCommand(
    {
      id: "emptyRecycleBin",
      title: "Empty Recycle Bin…",
      section: "Vaults",
      icon: Trash2,
      enabled: !empty,
      run: () => emptyRecycleBin(vault.id, node?.totalEntries ?? 0, actions),
    },
    useKeysActive(),
  );
  const [over, setOver] = useState(false);
  const accepts = (event: DragEvent) => event.dataTransfer.types.includes(ENTRIES_TYPE) || event.dataTransfer.types.includes(GROUP_TYPE);
  return (
    <div
      className={cn("vb-side-bottom vb-drop", over && "is-drop")}
      onDragOver={(event) => {
        if (!accepts(event)) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "move";
        setOver(true);
      }}
      onDragLeave={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOver(false);
      }}
      onDrop={(event) => {
        setOver(false);
        if (!accepts(event)) return;
        event.preventDefault();
        const entries = draggedEntries(event.dataTransfer.getData(ENTRIES_TYPE)).filter((entry) => entry.vault === vault.id);
        if (entries.length) return deleteEntries(entries, actions);
        const group = draggedGroup(event.dataTransfer.getData(GROUP_TYPE));
        if (group?.vault === vault.id) void deleteGroup(vault.id, group.group, actions, scope);
      }}
    >
      <ContextMenu>
        <ContextMenuTrigger asChild>
          <div>
            <NavItem scope={{ kind: "group", vault: vault.id, group: bin }} icon={<Trash2 />} label="Recycle Bin" count={node?.totalEntries || ""} />
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent className="w-[210px]">
          <ContextMenuItem icon={<Trash2 />} danger disabled={empty} onSelect={() => emptyRecycleBin(vault.id, node?.totalEntries ?? 0, actions)}>
            Empty Recycle Bin…
          </ContextMenuItem>
        </ContextMenuContent>
      </ContextMenu>
    </div>
  );
}

function SideFoot() {
  const { actions } = useShell();
  return (
    <div className="vb-side-foot">
      <button type="button" className="btn ghost sm" onClick={() => actions.showOpenVault()}>
        <Plus /> Open / New
      </button>
      <span className="spacer" />
      <Tooltip content="Commands" shortcut="palette">
        <button type="button" className="btn ghost sm icon" aria-label="Commands" onClick={actions.togglePalette}>
          <CircleHelp />
        </button>
      </Tooltip>
      <Tooltip content="Settings" shortcut="settings">
        <button type="button" className="btn ghost sm icon" aria-label="Settings" onClick={() => actions.openSettings()}>
          <Settings />
        </button>
      </Tooltip>
      <Tooltip content="Lock all Vaults" shortcut="lockAll">
        <button type="button" className="btn ghost sm icon" aria-label="Lock all Vaults" onClick={() => void api.lockAll().catch(showError)}>
          <Lock />
        </button>
      </Tooltip>
    </div>
  );
}

export function dotClass(tone: ReturnType<typeof vaultStatus>["tone"]): string {
  return tone === "ok" ? "" : tone;
}

export function findGroup(group: GroupNode, test: (group: GroupNode) => boolean): GroupNode | null {
  if (test(group)) return group;
  for (const child of group.children) {
    const found = findGroup(child, test);
    if (found) return found;
  }
  return null;
}

/** The Groups from the top Group down to `id`, or `[]` when it isn't in the tree. */
export function groupPath(group: GroupNode, id: string): GroupNode[] {
  if (group.id === id) return [group];
  for (const child of group.children) {
    const path = groupPath(child, id);
    if (path.length) return [group, ...path];
  }
  return [];
}

function showError(error: unknown) {
  toast(errorMessage(error), { icon: "error" });
}
