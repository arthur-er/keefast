// What the list and the detail both do to an Entry: copy a field, open its URL, delete it.

import { api, errorMessage } from "@/api";
import type { Copied, CopyTarget, EntryId, VaultId } from "@/bindings";
import { toast } from "@/kit";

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

export function openUrl(vault: VaultId, entry: EntryId) {
  void api.openEntryUrl(vault, entry).catch((error) => toast(errorMessage(error), { icon: "error" }));
}

/** Moves the Entry to the Recycle Bin, or deletes it for good after asking (Confirms A). */
export { deleteEntry } from "@/screens/dialogs/DeleteDialog";
