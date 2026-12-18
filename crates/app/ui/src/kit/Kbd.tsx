import { comboLabel, type ShortcutName, shownCombo, useShortcuts } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";

/** Key caps for a combo written as in DESIGN.md, `<Kbd combo="Escape" />`, or for one of the app's
 * shortcuts by its name, `<Kbd combo="copyPassword" />`, which shows the keys the user gave it in
 * Settings and follows them when they change. A shortcut without keys shows nothing. */
export function Kbd({ combo, className }: { combo: ShortcutName | (string & {}); className?: string }) {
  useShortcuts();
  const shown = shownCombo(combo);
  if (shown === null) return null;
  const keys = comboLabel(shown);
  return (
    <span className={cn("kbds", className)}>
      {keys.map((key, index) => (
        <kbd key={index}>{key}</kbd>
      ))}
    </span>
  );
}
