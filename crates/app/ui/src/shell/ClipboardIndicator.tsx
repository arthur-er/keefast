// The countdown to keefast clearing the clipboard (ADR 0004), in the toolbar while something
// keefast copied waits to be cleared, with Clear now; and the command palette's "Clear clipboard
// now". The seconds count down here from the snapshot's `clipboardClearsIn`, without asking the
// backend again, and stop when `clipboardCleared` says the clipboard was cleared.

import { useEffect, useRef, useState } from "react";
import { ClipboardCheck, ClipboardX } from "lucide-react";

import { api, errorMessage, onEvent } from "@/api";
import { useWorkspace } from "@/api/queries";
import { toast } from "@/kit";
import { useSecondsLeft } from "@/lib/now";

import { useAppCommand } from "./commands";

/** Seconds until keefast clears what it copied; `null` when nothing waits to be cleared. */
export function useClipboardSecondsLeft(): number | null {
  const { data, dataUpdatedAt } = useWorkspace();
  const clearsIn = data?.clipboardClearsIn ?? null;
  // The snapshot that was current when the clipboard was cleared counts down to nothing; a newer
  // one, after another copy, counts down again.
  const [clearedAt, setClearedAt] = useState<number | null>(null);
  const fetchedAt = useRef(dataUpdatedAt);
  useEffect(() => {
    fetchedAt.current = dataUpdatedAt;
  }, [dataUpdatedAt]);
  useEffect(() => onEvent("clipboardCleared", () => setClearedAt(fetchedAt.current)), []);
  const pending = clearsIn !== null && clearedAt !== dataUpdatedAt;
  return useSecondsLeft(pending ? dataUpdatedAt + clearsIn * 1000 : null);
}

/** Clears what keefast copied at once, and says so. */
export function clearClipboardNow() {
  api.clearClipboardNow().then(
    () => toast("Clipboard cleared", { icon: "check" }),
    (error: unknown) => toast(errorMessage(error), { icon: "error" }),
  );
}

/** The toolbar's countdown, while something keefast copied waits to be cleared. */
export function ClipboardIndicator() {
  const left = useClipboardSecondsLeft();
  if (left === null) return null;
  return (
    <div className="vb-clip">
      <ClipboardCheck className="ico-sm" aria-hidden />
      <span>
        Clipboard clears in <span className="mono">{left}s</span>
      </span>
      <button type="button" className="vb-clip-clear" onClick={clearClipboardNow}>
        Clear now
      </button>
    </div>
  );
}

/** Registers "Clear clipboard now", enabled while something keefast copied waits to be cleared. */
export function useClearClipboardCommand(active: boolean) {
  const pending = useWorkspace().data?.clipboardClearsIn != null;
  useAppCommand({ id: "clearClipboard", title: "Clear clipboard now", section: "App", icon: ClipboardX, enabled: pending, run: clearClipboardNow }, active);
}
