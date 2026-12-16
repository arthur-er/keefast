// The standalone Password Generator: password generator A's controls in a dialog of their own,
// for a password that isn't for an Entry yet, opened from the command palette, the toolbar or
// the generator's shortcut outside the Entry editor. Enter (or "Copy password") copies the
// password through keefast's clipboard as a secret, cleared after the usual wait, and closes.
// The password lives only in the generator while it is open: it goes when the dialog closes or
// a Vault locks, and nothing writes it anywhere.

import { useRef } from "react";
import { WandSparkles } from "lucide-react";
import { Dialog as DialogPrimitive } from "radix-ui";

import { api, errorMessage } from "@/api";
import { toast } from "@/kit";
import { SHORTCUTS } from "@/lib/shortcuts";
import { useAppCommand } from "@/shell/commands";
import { useKeysActive, useOnLock } from "@/shell/hooks";
import { useShell } from "@/shell/state";

import { Generator } from "./GeneratorPopover";
import "./generator-dialog.css";

/** Copies a generated password as a secret, saying so with the clipboard's countdown. */
export async function copyGenerated(password: string): Promise<boolean> {
  try {
    const copied = await api.copyText(password, true);
    toast(copied.clearsInSeconds !== null ? <>Password copied<span className="subtle"> · clipboard clears in</span></> : "Password copied", {
      icon: "clipboard",
      seconds: copied.clearsInSeconds ?? undefined,
    });
    return true;
  } catch (error) {
    toast(errorMessage(error), { icon: "error" });
    return false;
  }
}

export function GeneratorDialog({ onClose }: { onClose: () => void }) {
  const { actions } = useShell();
  const focus = useRef<HTMLDivElement>(null);
  useOnLock(onClose);
  return (
    <DialogPrimitive.Root open onOpenChange={(open) => !open && onClose()}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay className="scrim fixed">
          <DialogPrimitive.Content
            className="dialog gp gp-standalone outline-none"
            aria-describedby={undefined}
            onOpenAutoFocus={(event) => {
              event.preventDefault();
              focus.current?.focus({ preventScroll: true });
            }}
          >
            <DialogPrimitive.Title className="dialog-title gp-standalone-title">
              <WandSparkles className="ico-sm" /> Password Generator
            </DialogPrimitive.Title>
            <Generator
              focusRef={focus}
              useLabel="Copy password"
              onUse={(password) => void copyGenerated(password).then((copied) => copied && onClose())}
              onOpenSettings={() => {
                onClose();
                actions.openSettings("generator");
              }}
            />
          </DialogPrimitive.Content>
        </DialogPrimitive.Overlay>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

/** "Password Generator" in the palette, on the generator's keys while the Entry editor (whose
 * keys open its own generator) isn't open. */
export function useOpenGeneratorCommand() {
  const { state, actions } = useShell();
  const active = useKeysActive();
  useAppCommand(
    {
      id: "openGenerator",
      title: "Password Generator",
      section: "App",
      icon: WandSparkles,
      shortcut: state.detail === "edit" ? undefined : SHORTCUTS.generatePassword,
      run: () => actions.openOverlay({ kind: "generator" }),
    },
    active,
  );
}
