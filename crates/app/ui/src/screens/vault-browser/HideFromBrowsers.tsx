// "Hide from browsers", in an Entry's Browser access: KeePassXC's `BrowserHideEntry`. A hidden
// Entry is never offered to a site nor picked in the in-page palette. A Group that hides its
// Entries hides it whatever its own mark says, and so does the Recycle Bin, so the switch then
// shows on, can't be changed, and says why.

import { useId } from "react";

import { api, errorMessage } from "@/api";
import type { EntryDetail } from "@/bindings";
import { Switch, toast } from "@/kit";

/** Why the Entry is hidden from browsers whatever its own mark says, if it is. */
function hiddenAnyway(entry: EntryDetail): string | null {
  if (entry.inRecycleBin) return "In the Recycle Bin: the Companion extension never offers it to a site.";
  if (entry.groupHidingFromBrowser !== null) {
    return `Hidden by its Group ${entry.groupHidingFromBrowser}: the Companion extension never offers its Entries to a site.`;
  }
  return null;
}

export function HideFromBrowsers({ entry }: { entry: EntryDetail }) {
  const hint = useId();
  const anyway = hiddenAnyway(entry);
  const set = (hidden: boolean) =>
    void api.setHiddenFromBrowser(entry.vault, entry.id, hidden).catch((error) => toast(errorMessage(error), { icon: "error" }));
  return (
    <label className="vb-hide hstack mt-3 cursor-default gap-2">
      <Switch
        checked={anyway !== null || entry.hiddenFromBrowser}
        disabled={anyway !== null}
        onCheckedChange={set}
        label="Hide from browsers"
        describedBy={hint}
      />
      <span className="vstack gap-0">
        <span>Hide from browsers</span>
        <span id={hint} className="hint">
          {anyway ?? "The Companion extension never offers this Entry to a site."}
        </span>
      </span>
    </label>
  );
}
