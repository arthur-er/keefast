// keefast's keyboard commands beside the fill shortcut (ADR 0007): opening the Command palette
// even on a site with one Entry, filling a TOTP code, filling a new password from keefast's
// generator, and filling a Card, always through the palette (ADR 0010). They are declared with no
// key, for the user to bind at the browser's shortcuts page: pressing one is the user's gesture
// that grants `activeTab` for the page, as a context menu click is.
import type { OpenPaletteOptions } from "./context-menu";
import type { Companion } from "./companion";
import type { Status } from "./keefast";
import type { PaletteMode } from "./messages";

/** The commands, by the names the manifest declares them under, with what the browser shows. */
export const KEYBOARD_COMMANDS = {
  "open-palette": "Open keefast's Command palette on this page",
  "fill-totp": "Fill this page's TOTP code",
  "generate-password": "Fill a new password from keefast's generator",
  "fill-card": "Choose a card to fill on this page",
} as const;

export type KeyboardCommand = keyof typeof KEYBOARD_COMMANDS;

/** What the commands need of the service worker. */
export interface KeyboardCommandDeps {
  companion: Pick<Companion, "shortcut">;
  status(): Promise<Status | "failed">;
  openPalette(tab: number, mode: PaletteMode, options?: OpenPaletteOptions): Promise<boolean>;
  openPopup(): Promise<void>;
}

export function isKeyboardCommand(command: string): command is KeyboardCommand {
  return Object.hasOwn(KEYBOARD_COMMANDS, command);
}

/**
 * Does what the user pressed `command` for in `tab`. When keefast isn't ready, or the page can't
 * be filled, the popup says why.
 */
export async function handleKeyboardCommand(
  command: KeyboardCommand,
  tab: number,
  deps: KeyboardCommandDeps,
): Promise<void> {
  const status = await deps.status().catch(() => "failed" as const);
  if (status !== "paired") {
    await deps.openPopup();
    return;
  }
  const openOrPopup = async (mode: PaletteMode, options?: OpenPaletteOptions) => {
    if (!(await deps.openPalette(tab, mode, options))) await deps.openPopup();
  };
  switch (command) {
    case "open-palette":
      await openOrPopup("entries");
      return;
    case "fill-totp": {
      const outcome = await deps.companion.shortcut(tab, "totp").catch(() => "choose" as const);
      if (outcome === "choose") await openOrPopup("entries", { fillPart: "totp" });
      return;
    }
    case "generate-password":
      await openOrPopup("generate");
      return;
    case "fill-card":
      // A Card is never filled unpicked (ADR 0010).
      await openOrPopup("payment");
      return;
  }
}
