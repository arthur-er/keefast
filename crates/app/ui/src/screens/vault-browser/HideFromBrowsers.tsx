// "Hide from browsers", in an Entry's Browser access: KeePassXC's `BrowserHideEntry`. A hidden
// Entry is never offered to a site nor picked in the in-page palette; a Group that hides its
// Entries hides it whatever this says.

import { api, errorMessage } from "@/api";
import type { EntryDetail } from "@/bindings";
import { Switch, toast } from "@/kit";

export function HideFromBrowsers({ entry }: { entry: EntryDetail }) {
  const set = (hidden: boolean) =>
    void api.setHiddenFromBrowser(entry.vault, entry.id, hidden).catch((error) => toast(errorMessage(error), { icon: "error" }));
  return (
    <label className="vb-hide hstack mt-3 cursor-default gap-2">
      <Switch checked={entry.hiddenFromBrowser} onCheckedChange={set} label="Hide from browsers" />
      <span className="vstack gap-0">
        <span>Hide from browsers</span>
        <span className="hint">The Companion extension never offers this Entry to a site.</span>
      </span>
    </label>
  );
}
