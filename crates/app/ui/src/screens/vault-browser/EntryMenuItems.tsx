// The items an Entry's menus share, in the Entry list's right-click menu and the detail's More
// (…) menu: Edit, Show History, Move to Group…, Duplicate, Set Colour and, in the Recycle Bin,
// Restore. Each menu adds its own copies and Delete around them.

import type { ComponentType, ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ArchiveRestore, Check, CopyPlus, FolderInput, History, Palette, Pencil } from "lucide-react";

import type { Color, EntryId, VaultId } from "@/bindings";
import {
  ColorDot, ContextMenuItem, ContextMenuSeparator, ContextMenuSub, ContextMenuSubContent, ContextMenuSubTrigger, MenuItem,
  MenuSeparator, MenuSub, MenuSubContent, MenuSubTrigger,
} from "@/kit";
import { SHORTCUTS } from "@/lib/shortcuts";
import { COLOR_NAMES, COLORS } from "@/shell/Sidebar";
import { useShell } from "@/shell/state";
import { useView } from "@/shell/view";

import { colorEntries, duplicateEntry, moveEntries, restoreEntries } from "./actions";

interface ItemProps {
  icon?: ReactNode;
  shortcut?: string;
  trailing?: ReactNode;
  disabled?: boolean;
  onSelect?: (event: Event) => void;
  children: ReactNode;
}

interface Primitives {
  Item: ComponentType<ItemProps>;
  Separator: ComponentType;
  Sub: ComponentType<{ children: ReactNode }>;
  SubTrigger: ComponentType<{ icon?: ReactNode; children: ReactNode }>;
  SubContent: ComponentType<{ className?: string; children: ReactNode }>;
}

export const CONTEXT_MENU: Primitives = {
  Item: ContextMenuItem,
  Separator: ContextMenuSeparator,
  Sub: ContextMenuSub,
  SubTrigger: ContextMenuSubTrigger,
  SubContent: ContextMenuSubContent,
};

export const DROPDOWN_MENU: Primitives = {
  Item: MenuItem,
  Separator: MenuSeparator,
  Sub: MenuSub,
  SubTrigger: MenuSubTrigger,
  SubContent: MenuSubContent,
};

export interface ManagedEntry {
  vault: VaultId;
  id: EntryId;
  title: string;
  color: Color | null;
  inRecycleBin: boolean;
}

/** Edit, Show History, Move to Group…, Duplicate, Set Colour and Restore, for one Entry.
 * `onEdit` and `onHistory` first select it, where the menu isn't the selected Entry's. */
export function EntryManageItems({
  menu,
  entry,
  onEdit,
  onHistory,
}: {
  menu: Primitives;
  entry: ManagedEntry;
  onEdit: () => void;
  onHistory: () => void;
}) {
  const { actions } = useShell();
  const client = useQueryClient();
  const scope = useView()?.scope;
  const { Item, Separator, Sub, SubTrigger, SubContent } = menu;
  const key = { vault: entry.vault, entry: entry.id };
  return (
    <>
      <Item icon={<Pencil />} shortcut={SHORTCUTS.edit[0]} onSelect={onEdit}>
        Edit
      </Item>
      <Item icon={<History />} shortcut={SHORTCUTS.history[0]} onSelect={onHistory}>
        Show History
      </Item>
      <Separator />
      {entry.inRecycleBin && (
        <Item icon={<ArchiveRestore />} onSelect={() => restoreEntries([key], actions, entry.title)}>
          Restore
        </Item>
      )}
      <Item icon={<FolderInput />} onSelect={() => moveEntries([key], actions)}>
        Move to Group…
      </Item>
      <Item
        icon={<CopyPlus />}
        shortcut={SHORTCUTS.duplicateEntry[0]}
        disabled={entry.inRecycleBin}
        onSelect={() => duplicateEntry(entry.vault, entry.id, actions, scope, client)}
      >
        Duplicate
      </Item>
      <Sub>
        <SubTrigger icon={<Palette />}>Set Colour</SubTrigger>
        <SubContent className="w-[160px]">
          <ColorItems menu={menu} current={entry.color} onPick={(color) => colorEntries([key], color, actions)} />
        </SubContent>
      </Sub>
    </>
  );
}

/** The colours to mark Entries with, and None. */
export function ColorItems({ menu, current, onPick }: { menu: Primitives; current?: Color | null; onPick: (color: Color | null) => void }) {
  const { Item, Separator } = menu;
  return (
    <>
      {COLORS.map((color) => (
        <Item key={color} icon={<ColorDot color={color} />} trailing={current === color && <Check className="vb-menu-check" />} onSelect={() => onPick(color)}>
          {COLOR_NAMES[color]}
        </Item>
      ))}
      <Separator />
      <Item trailing={current === null && <Check className="vb-menu-check" />} onSelect={() => onPick(null)}>
        None
      </Item>
    </>
  );
}
