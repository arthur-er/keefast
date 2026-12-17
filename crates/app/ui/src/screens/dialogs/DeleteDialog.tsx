// Deleting an Entry, several, or a Group: moved to the Recycle Bin at once, with Undo in the toast
// for Entries, or, when that deletes any for good (in the Recycle Bin already, or the Vault has
// none), after asking in Confirms A's delete dialog (`ShellState.overlay` kind `delete`).

import { type ReactNode, useState } from "react";
import { ArchiveRestore, Folder, Trash2 } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { EntriesChanged, EntryId, EntryKey, GroupId, Scope, VaultId } from "@/bindings";
import { useEntry, useGroups } from "@/api/queries";
import { Button, GroupIcon, toast } from "@/kit";
import { hostOf } from "@/lib/format";
import { EntryAvatar } from "@/screens/vault-browser/EntryList";
import type { DeleteOverlay, ShellActions } from "@/shell/state";
import { showView, useView } from "@/shell/view";

import { DialogFrame, Tile } from "./DialogFrame";
import { contentsLine, findGroup, groupsInside } from "./logic";

import "./dialogs.css";

const fail = (error: unknown) => toast(errorMessage(error), { icon: "error" });

/** "3 Entries", "1 Entry". */
export const entriesCount = (count: number) => (count === 1 ? "1 Entry" : `${count} Entries`);

/** " · 1 skipped", when a change to several Entries skipped some. */
export const skippedNote = (changed: EntriesChanged) =>
  changed.skipped.length > 0 ? <span className="subtle"> · {changed.skipped.length} skipped</span> : null;

/** Says Entries moved to the Recycle Bin, with Undo putting each back where it was. */
export function toastMovedToBin(entries: EntryKey[], what: ReactNode = "Moved to the Recycle Bin") {
  toast(what, {
    icon: Trash2,
    action: entries.length > 0 ? { label: "Undo", run: () => void undoDelete(entries) } : undefined,
  });
}

async function undoDelete(entries: EntryKey[]) {
  try {
    const changed = await api.restoreEntries(entries);
    toast(changed.skipped.length ? <>Restored {entriesCount(changed.done.length)}{skippedNote(changed)}</> : "Restored", { icon: ArchiveRestore });
  } catch (error) {
    fail(error);
  }
}

/** Deletes the Entry, asking first when that deletes it for good. */
export async function deleteEntry(vault: VaultId, entry: EntryId, shell: ShellActions) {
  try {
    const detail = await api.getEntry(vault, entry);
    if (detail.deletesForGood) return shell.openOverlay({ kind: "delete", vault, item: { kind: "entry", entry } });
    await api.deleteEntry(vault, entry);
    toastMovedToBin([{ vault, entry }]);
  } catch (error) {
    fail(error);
  }
}

/** Deletes the Group and everything in it, asking first when that deletes it for good. */
export async function deleteGroup(vault: VaultId, group: GroupId, shell: ShellActions, scope?: Scope) {
  try {
    if (await api.deletesGroupForGood(vault, group)) {
      return shell.openOverlay({ kind: "delete", vault, item: { kind: "group", group } });
    }
    await removeGroup(vault, group, scope);
    toast("Moved to the Recycle Bin", { icon: Trash2 });
  } catch (error) {
    fail(error);
  }
}

/** Deletes the Group, and leaves it for its Vault if the list showed it or a Group in it. */
async function removeGroup(vault: VaultId, group: GroupId, scope?: Scope) {
  const tree = await api.listGroups(vault);
  const node = findGroup(tree, group);
  await api.deleteGroup(vault, group);
  if (scope?.kind !== "group" || scope.vault !== vault || !node) return;
  if ([node, ...groupsInside(node)].some((inside) => inside.id === scope.group)) {
    showView({ scope: { kind: "vault", vault }, entry: null });
  }
}

/** "Delete this Entry for good?" with the Entry, or the Group with what is in it. Nothing on the
 * keyboard deletes: Cancel has the focus, so Enter and Escape both cancel, and only a click on
 * "Delete for good" (or tabbing to it) deletes. */
export function DeleteDialog({ overlay, onClose }: { overlay: DeleteOverlay; onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const scope = useView()?.scope;
  const { vault, item } = overlay;
  const entry = useEntry(vault, item.kind === "entry" ? item.entry : undefined).data;
  const tree = useGroups(item.kind === "group" ? vault : undefined).data;
  const group = item.kind === "group" && tree ? findGroup(tree, item.group) : null;
  const name = item.kind === "entry" ? entry?.title : item.kind === "group" ? group?.name : undefined;
  const inBin = item.kind === "entry" ? entry?.inRecycleBin : item.kind === "group" ? group?.inRecycleBin : undefined;

  const remove = async () => {
    setBusy(true);
    try {
      if (item.kind === "entries") {
        const changed = await api.deleteEntries(item.entries);
        const moved = changed.done.length - item.forGood;
        toast(
          <>
            Deleted {entriesCount(changed.done.length)}
            {moved > 0 && <span className="subtle"> · {moved} to the Recycle Bin</span>}
            {skippedNote(changed)}
          </>,
          { icon: Trash2 },
        );
        return;
      }
      if (item.kind === "entry") await api.deleteEntry(vault, item.entry);
      else await removeGroup(vault, item.group, scope);
      toast(name ? <>Deleted <b>{name}</b></> : "Deleted", { icon: Trash2 });
    } catch (error) {
      fail(error);
    } finally {
      onClose();
    }
  };

  return (
    <DialogFrame
      role="alertdialog"
      width={440}
      tight
      lead={
        <Tile tone="danger">
          <Trash2 />
        </Tile>
      }
      title={
        item.kind === "entry"
          ? "Delete this Entry for good?"
          : item.kind === "entries"
            ? `Delete ${entriesCount(item.entries.length)}?`
            : "Delete this Group and everything in it for good?"
      }
      description={
        item.kind === "entries" && item.forGood < item.entries.length
          ? `${entriesCount(item.forGood)} will be deleted for good, as ${item.forGood === 1 ? "it is" : "they are"} in the Recycle Bin or in a Vault without one; the others move to the Recycle Bin. This cannot be undone.`
          : item.kind === "entries"
            ? "They will be deleted for good. This cannot be undone."
            : "This cannot be undone."
      }
      onEscape={onClose}
      actions={
        <>
          <Button autoFocus onClick={onClose} shortcut="Esc">
            Cancel
          </Button>
          <Button variant="danger" disabled={busy} onClick={() => void remove()}>
            Delete for good
          </Button>
        </>
      }
    >
      {item.kind !== "entries" && <div className="dg-subject">
        {item.kind === "entry" ? (
          entry ? <EntryAvatar entry={entry} size={28} /> : <span className="dg-gico" />
        ) : (
          <span className="dg-gico">{group ? <GroupIcon icon={group.icon} /> : <Folder />}</span>
        )}
        <div className="min-w-0">
          <div className="t truncate">{name ?? " "}</div>
          <div className="u truncate">
            {item.kind === "entry"
              ? entry && [entry.username, hostOf(entry.url)].filter(Boolean).join(" · ")
              : group && contentsLine(group)}
          </div>
        </div>
        {inBin !== undefined && (
          <span className="badge">
            <Trash2 className="ico-sm" />
            {inBin ? "Recycle Bin" : "No Recycle Bin"}
          </span>
        )}
      </div>}
    </DialogFrame>
  );
}
