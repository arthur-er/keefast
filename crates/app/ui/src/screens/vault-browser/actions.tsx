// What the list, the detail, the sidebar and the command palette all do to Entries: copy a field,
// open its URL, delete, restore, duplicate, move, tag and colour them, one or the several the
// user selected, and empty the Recycle Bin.
//
// Anything that changes Entries goes through `ShellActions.leave` first, so the Entry editor asks
// before its unsaved changes are dropped (or are overtaken by a change made under it). A change
// to several Entries is one command, so one save; its toast says which Entries it skipped.

import type { QueryClient } from "@tanstack/react-query";
import { ArchiveRestore, CopyPlus, FolderInput, Palette, Tag, Trash2 } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { Color, Copied, CopyTarget, EntryId, EntryKey, EntryLink, GroupId, Scope, VaultId } from "@/bindings";
import { toast } from "@/kit";
import { findGroup } from "@/screens/dialogs/logic";
import type { ShellActions } from "@/shell/state";
import { showView } from "@/shell/view";

const fail = (error: unknown) => toast(errorMessage(error), { icon: "error" });

/** Copies a field, says so with the clipboard's countdown, and resolves whether it copied. */
export function copyField(vault: VaultId, entry: EntryId, field: CopyTarget, what: string): Promise<boolean> {
  return copied(api.copyField(vault, entry, field), what);
}

/** Shows that something was copied, the toast counting down to the clipboard clearing when it will. */
export async function copied(copy: Promise<Copied>, what: string): Promise<boolean> {
  try {
    const done = await copy;
    toast(done.clearsInSeconds !== null ? <>{what} copied<span className="subtle"> · clipboard clears in</span></> : `${what} copied`, {
      icon: "clipboard",
      seconds: done.clearsInSeconds ?? undefined,
    });
    return true;
  } catch (error) {
    toast(errorMessage(error), { icon: "info" });
    return false;
  }
}

/** Copies a value the UI holds that isn't saved in a Vault yet, such as an edited or generated
 * password, through keefast's clipboard: kept out of clipboard history when `sensitive`, and
 * cleared after the wait, as a saved field is. */
export function copyValue(text: string, what: string, sensitive: boolean): Promise<boolean> {
  return copied(api.copyText(text, sensitive), what);
}

/** Opens the Entry's URL, one of its other URLs, or an address in its notes. The backend opens
 * only `http:` and `https:` addresses. */
export function openUrl(vault: VaultId, entry: EntryId, link: EntryLink = { kind: "url" }) {
  void api.openEntryUrl(vault, entry, link).catch((error) => toast(errorMessage(error), { icon: "error" }));
}

/** Moves the Entry to the Recycle Bin, with Undo, or deletes it for good after asking (Confirms A). */
export { deleteEntry, entriesCount, skippedNote, toastMovedToBin } from "@/screens/dialogs/DeleteDialog";
import { entriesCount, skippedNote, toastMovedToBin } from "@/screens/dialogs/DeleteDialog";

/** The name of a Group, for a toast: the Vault's name for its top Group. */
async function groupName(vault: VaultId, group: GroupId): Promise<string | null> {
  try {
    const tree = await api.listGroups(vault);
    if (tree.id === group) return tree.name;
    return findGroup(tree, group)?.name ?? null;
  } catch {
    return null;
  }
}

/** Moves Entries out of the Recycle Bin, each back to the Group it was deleted from (or the top
 * Group when that is gone), and says where one went. Undoing a delete does the same. */
export function restoreEntries(entries: EntryKey[], shell: ShellActions, title?: string) {
  shell.leave(() => void restore(entries, title));
}

async function restore(entries: EntryKey[], title?: string) {
  try {
    const [only] = entries;
    if (entries.length === 1 && only) {
      const { vault, entry } = only;
      const to = await api.restoreEntry(vault, entry);
      const name = await groupName(vault, to);
      toast(
        <>
          Restored {title ? <b>{title}</b> : "the Entry"}
          {name && <> to {name}</>}
        </>,
        { icon: ArchiveRestore },
      );
      return;
    }
    const changed = await api.restoreEntries(entries);
    toast(<>Restored {entriesCount(changed.done.length)}{skippedNote(changed)}</>, { icon: ArchiveRestore });
  } catch (error) {
    fail(error);
  }
}

/** Makes a copy of the Entry beside it and selects it, keeping the list's scope. */
export function duplicateEntry(vault: VaultId, entry: EntryId, shell: ShellActions, scope: Scope | undefined, client: QueryClient) {
  shell.leave(async () => {
    try {
      const copy = await api.duplicateEntry(vault, entry);
      // The list has it before it's selected: a list without it would select its first Entry.
      await client.refetchQueries({ queryKey: ["entries"], type: "active" });
      shell.showEntry();
      showView({ scope: scope ?? { kind: "vault", vault }, entry: { vault, entry: copy } });
      toast("Duplicated", { icon: CopyPlus });
    } catch (error) {
      fail(error);
    }
  });
}

/** Opens Move to Group… for the Entries, which must be of one Vault. */
export function moveEntries(entries: EntryKey[], shell: ShellActions) {
  const vaults = new Set(entries.map((key) => key.vault));
  const [first] = entries;
  if (!first) return;
  if (vaults.size > 1) return void toast("Entries move within their own Vault: select Entries of one Vault.", { icon: "info" });
  shell.leave(() => shell.openOverlay({ kind: "move", vault: first.vault, item: { kind: "entries", entries } }));
}

/** Moves the Entries into a Group of their Vault at once, as dropping them on it does. */
export function moveEntriesTo(entries: EntryKey[], vault: VaultId, to: GroupId, toName: string, shell: ShellActions) {
  shell.leave(async () => {
    try {
      const changed = await api.moveEntries(vault, entries, to);
      if (changed.done.length === 0) {
        return void toast(changed.skipped.length ? `Already in ${toName}, or in another Vault` : "Nothing to move", { icon: "info" });
      }
      toast(
        <>
          Moved {entriesCount(changed.done.length)} to {toName}
          {skippedNote(changed)}
        </>,
        { icon: FolderInput },
      );
    } catch (error) {
      fail(error);
    }
  });
}

/** Deletes the Entries: to the Recycle Bin at once, with Undo, or after asking when that deletes
 * any of them for good. */
export function deleteEntries(entries: EntryKey[], shell: ShellActions) {
  const [first] = entries;
  if (!first) return;
  shell.leave(async () => {
    try {
      const forGood = await api.entriesDeletedForGood(entries);
      if (forGood > 0) {
        return shell.openOverlay({ kind: "delete", vault: first.vault, item: { kind: "entries", entries, forGood } });
      }
      const changed = await api.deleteEntries(entries);
      toastMovedToBin(changed.done, <>Moved {entriesCount(changed.done.length)} to the Recycle Bin{skippedNote(changed)}</>);
    } catch (error) {
      fail(error);
    }
  });
}

/** Adds tags (split on commas) to the Entries. */
export function tagEntries(entries: EntryKey[], text: string, shell: ShellActions) {
  const typed = text.trim();
  if (!typed || entries.length === 0) return;
  shell.leave(async () => {
    try {
      const changed = await api.editEntries(entries, { kind: "addTags", text: typed });
      toast(
        <>
          Tagged {entriesCount(changed.done.length)} <b>{typed}</b>
          {skippedNote(changed)}
        </>,
        { icon: Tag },
      );
    } catch (error) {
      fail(error);
    }
  });
}

/** Marks the Entries with a colour, or with `null` takes it off. */
export function colorEntries(entries: EntryKey[], color: Color | null, shell: ShellActions) {
  if (entries.length === 0) return;
  shell.leave(async () => {
    try {
      const changed = await api.editEntries(entries, { kind: "setColor", color });
      if (entries.length > 1 || changed.skipped.length > 0) {
        toast(
          <>
            {color ? "Coloured" : "Took the colour off"} {entriesCount(changed.done.length)}
            {skippedNote(changed)}
          </>,
          { icon: Palette },
        );
      }
    } catch (error) {
      fail(error);
    }
  });
}

/** Asks, then deletes everything in the Vault's Recycle Bin for good. It can't be undone, so the
 * confirmation starts on Cancel and nothing on the keyboard empties it. */
export function emptyRecycleBin(vault: VaultId, count: number, shell: ShellActions) {
  shell.confirm({
    title: "Empty the Recycle Bin?",
    description:
      count > 0
        ? `${entriesCount(count)} and the Groups in the Recycle Bin will be deleted for good. This cannot be undone.`
        : "Everything in the Recycle Bin will be deleted for good. This cannot be undone.",
    confirmLabel: "Empty Recycle Bin",
    danger: true,
    onConfirm: async () => {
      try {
        const emptied = await api.emptyRecycleBin(vault);
        toast(emptied.entries + emptied.groups > 0 ? `Deleted ${entriesCount(emptied.entries)} for good` : "The Recycle Bin was empty", { icon: Trash2 });
      } catch (error) {
        fail(error);
      }
    },
  });
}
