// What every master password input shares: a warning while Caps Lock is on, and hiding a revealed
// master password again when the window loses the focus, so it isn't left readable on screen when
// the user switches away (ADR 0004). Open a Vault, the Locked Vault card, New Vault and Change
// master key all use them.

import { useEffect, useState } from "react";
import { ArrowBigUp } from "lucide-react";

import { cn } from "@/lib/utils";

/** Whether Caps Lock is on, as the last key press or click in the window said: browsers tell it
 * only with an event. Off until then. */
export function useCapsLock(): boolean {
  const [on, setOn] = useState(false);
  useEffect(() => {
    const read = (event: KeyboardEvent | MouseEvent) => {
      if (typeof event.getModifierState === "function") setOn(event.getModifierState("CapsLock"));
    };
    const off = () => setOn(false);
    window.addEventListener("keydown", read, true);
    window.addEventListener("keyup", read, true);
    window.addEventListener("mousedown", read, true);
    // Away from the window, Caps Lock may change unseen: say nothing until the next event.
    window.addEventListener("blur", off);
    return () => {
      window.removeEventListener("keydown", read, true);
      window.removeEventListener("keyup", read, true);
      window.removeEventListener("mousedown", read, true);
      window.removeEventListener("blur", off);
    };
  }, []);
  return on;
}

/** "Caps Lock is on", under a master password input, while it is. */
export function CapsLockHint({ className }: { className?: string }) {
  const on = useCapsLock();
  if (!on) return null;
  return (
    <span className={cn("caps-hint", className)} role="status">
      <ArrowBigUp className="ico-sm" /> Caps Lock is on
    </span>
  );
}

/** Whether a master password shows in clear, hidden again whenever the window loses the focus. */
export function useRevealed(): [boolean, (shown: boolean) => void] {
  const [shown, setShown] = useState(false);
  useEffect(() => {
    if (!shown) return;
    const hide = () => setShown(false);
    window.addEventListener("blur", hide);
    return () => window.removeEventListener("blur", hide);
  }, [shown]);
  return [shown, setShown];
}
