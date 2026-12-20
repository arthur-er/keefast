// "Hide from browsers", in an Entry's Browser access: KeePassXC's `BrowserHideEntry`. A hidden
// Entry is never offered to a site nor picked in the in-page palette. A Group that hides its
// Entries hides it whatever its own mark says, so the switch then shows on, can't be changed,
// and names that Group.

import { api, errorMessage } from "@/api";
import type { EntryDetail } from "@/bindings";
import { Switch, toast } from "@/kit";

export function HideFromBrowsers({ entry }: { entry: EntryDetail }) {
  const byGroup = entry.groupHidingFromBrowser;
  const set = (hidden: boolean) =>
    void api.setHiddenFromBrowser(entry.vault, entry.id, hidden).catch((error) => toast(errorMessage(error), { icon: "error" }));
  return (
    <label className="vb-hide hstack mt-3 cursor-default gap-2">
      <Switch checked={byGroup !== null || entry.hiddenFromBrowser} disabled={byGroup !== null} onCheckedChange={set} label="Hide from browsers" />
      <span className="vstack gap-0">
        <span>Hide from browsers</span>
        <span className="hint">
          {byGroup !== null ? `Hidden by its Group ${byGroup}: the Companion extension never offers its Entries to a site.` : "The Companion extension never offers this Entry to a site."}
        </span>
      </span>
    </label>
  );
}
