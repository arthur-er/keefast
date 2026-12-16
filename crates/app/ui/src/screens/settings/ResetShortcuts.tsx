// Reset all shortcuts, under General Settings' keyboard shortcuts: every shortcut the user changed
// gets its default keys back, once the user confirms (Cancel first).

import { RotateCcw } from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";

import { api, errorMessage } from "@/api";
import { keys, useSettings } from "@/api/queries";
import { Button, toast } from "@/kit";
import { useShell } from "@/shell/state";

/** Gives every shortcut in `changed` its default keys back. */
export async function resetShortcuts(changed: readonly string[]): Promise<void> {
  for (const name of changed) await api.setShortcut(name, null);
}

export function ResetShortcutsRow() {
  const { actions } = useShell();
  const client = useQueryClient();
  const changed = Object.keys(useSettings().data?.shortcuts ?? {});
  const many = `${changed.length} shortcut${changed.length === 1 ? "" : "s"}`;
  const reset = () =>
    actions.confirm({
      title: "Reset all shortcuts?",
      description: `The ${many} you changed get their default keys back.`,
      confirmLabel: "Reset",
      danger: true,
      onConfirm: async () => {
        try {
          await resetShortcuts(changed);
          toast("Every shortcut has its default keys again.", { icon: RotateCcw });
        } catch (error) {
          toast(errorMessage(error), { icon: "error" });
        } finally {
          await client.invalidateQueries({ queryKey: keys.settings });
        }
      },
    });
  return (
    <div className="kreset-all">
      <Button size="sm" variant="ghost" disabled={changed.length === 0} title={changed.length === 0 ? "Every shortcut has its default keys" : undefined} onClick={reset}>
        <RotateCcw /> Reset all shortcuts
      </Button>
    </div>
  );
}
