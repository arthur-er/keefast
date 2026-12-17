// keefast's items in the browser's context menu (ADR 0007): choosing an Entry in the command
// palette, filling the site's Entry or one of its fields into the input the user right-clicked,
// filling a new password from keefast's generator, filling a Card, always through the palette
// (ADR 0010), and having keefast copy an Entry's field to the clipboard itself. Clicking an item
// is what lets the extension into the page, as `activeTab` grants: it needs no host permission.
import type { ChosenFrame, Companion } from "./companion";
import { KeefastError, type CopyableField, type Status } from "./keefast";
import type { PaletteMode } from "./messages";
import type { FillPart } from "./target-fill";

/** keefast's items, by the ids the browser names them by when clicked. */
export const MENU_IDS = {
  choose: "keefast-choose",
  fill: "keefast-fill",
  fillUsername: "keefast-fill-username",
  fillPassword: "keefast-fill-password",
  fillTotp: "keefast-fill-totp",
  sep1: "keefast-sep-1",
  generate: "keefast-generate",
  fillCard: "keefast-fill-card",
  sep2: "keefast-sep-2",
  copyUsername: "keefast-copy-username",
  copyPassword: "keefast-copy-password",
  copyTotp: "keefast-copy-totp",
} as const;

type MenuContext = "editable" | "page" | "frame";

/** An item as `contextMenus.create` takes it. */
export type MenuDefinition =
  | {
      id: string;
      type?: "normal";
      title: string;
      contexts: [MenuContext, ...MenuContext[]];
      documentUrlPatterns: string[];
    }
  | {
      id: string;
      type: "separator";
      contexts: [MenuContext, ...MenuContext[]];
      documentUrlPatterns: string[];
    };

/** Only web pages: the extension fills nothing else. */
const WEB_PAGES = ["http://*/*", "https://*/*"];
const PAGE_AND_EDITABLE: [MenuContext, ...MenuContext[]] = ["editable", "page"];
const ALL_WEB: [MenuContext, ...MenuContext[]] = ["editable", "page", "frame"];

/** keefast's items, which the browser shows in a submenu named after the extension. */
export const CONTEXT_MENU_ITEMS: readonly MenuDefinition[] = [
  {
    id: MENU_IDS.choose,
    title: "Choose Entry with keefast…",
    contexts: ALL_WEB,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.fill,
    title: "Fill sign-in",
    contexts: PAGE_AND_EDITABLE,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.fillUsername,
    title: "Fill username only",
    contexts: PAGE_AND_EDITABLE,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.fillPassword,
    title: "Fill password only",
    contexts: PAGE_AND_EDITABLE,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.fillTotp,
    title: "Fill TOTP code",
    contexts: PAGE_AND_EDITABLE,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.sep1,
    type: "separator",
    contexts: PAGE_AND_EDITABLE,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.generate,
    title: "Generate & fill password",
    contexts: PAGE_AND_EDITABLE,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.fillCard,
    title: "Fill Card",
    contexts: ALL_WEB,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.sep2,
    type: "separator",
    contexts: ALL_WEB,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.copyUsername,
    title: "Copy username",
    contexts: ALL_WEB,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.copyPassword,
    title: "Copy password",
    contexts: ALL_WEB,
    documentUrlPatterns: WEB_PAGES,
  },
  {
    id: MENU_IDS.copyTotp,
    title: "Copy TOTP code",
    contexts: ALL_WEB,
    documentUrlPatterns: WEB_PAGES,
  },
];

/** What the command palette is opened for, beyond its mode. */
export interface OpenPaletteOptions {
  /** For a Card, the frame the user right-clicked or clicked keefast's icon in. */
  frame?: ChosenFrame;
  /** Filling only one field of the Entry picked. */
  fillPart?: FillPart;
  /** Copying a field of the Entry picked, in `copy` mode. */
  copyField?: CopyableField;
}

/** What the context menu needs of the service worker. */
export interface ContextMenuDeps {
  companion: Companion;
  status(): Promise<Status | "failed">;
  /** Remembers the input the user right-clicked, before the palette takes focus. */
  captureTarget(tab: number): Promise<void>;
  openPalette(tab: number, mode: PaletteMode, options?: OpenPaletteOptions): Promise<boolean>;
  openPopup(): Promise<void>;
  /** Shows on the toolbar button, for a moment, whether keefast copied. */
  showCopied(tab: number, copied: boolean): Promise<void>;
}

/** The frame the user right-clicked in, if it is a web page. */
function frameFromUrl(frameUrl?: string): ChosenFrame | undefined {
  if (!frameUrl) return undefined;
  try {
    const parsed = new URL(frameUrl);
    if (parsed.protocol !== "https:" && parsed.protocol !== "http:") return undefined;
    return { url: parsed.href, origin: parsed.origin };
  } catch {
    return undefined;
  }
}

/**
 * Does what the user clicked in the context menu in `tab`, in the frame at `frameUrl` if they
 * right-clicked in a frame. When keefast isn't ready, the popup says why; when the user must
 * choose an Entry, the palette opens.
 */
export async function handleContextMenuClick(
  menuItemId: string,
  tab: number,
  frameUrl: string | undefined,
  deps: ContextMenuDeps,
): Promise<void> {
  const status = await deps.status().catch(() => "failed" as const);
  if (status !== "paired") {
    await deps.openPopup();
    return;
  }

  const openOrPopup = async (mode: PaletteMode, options?: OpenPaletteOptions) => {
    if (!(await deps.openPalette(tab, mode, options))) {
      await deps.openPopup();
    }
  };

  switch (menuItemId) {
    case MENU_IDS.choose:
      await openOrPopup("entries");
      return;
    case MENU_IDS.fill: {
      const outcome = await deps.companion.shortcut(tab, "login").catch(() => "choose" as const);
      if (outcome === "choose") await openOrPopup("entries");
      return;
    }
    case MENU_IDS.fillUsername:
    case MENU_IDS.fillPassword:
    case MENU_IDS.fillTotp: {
      const part: Exclude<FillPart, "login"> =
        menuItemId === MENU_IDS.fillUsername
          ? "username"
          : menuItemId === MENU_IDS.fillPassword
            ? "password"
            : "totp";
      await deps.captureTarget(tab);
      const outcome = await deps.companion.shortcut(tab, part).catch(() => "choose" as const);
      if (outcome === "choose") await openOrPopup("entries", { fillPart: part });
      return;
    }
    case MENU_IDS.generate: {
      await deps.captureTarget(tab);
      let filled = false;
      try {
        filled = await deps.companion.generateAndFill(tab);
      } catch (error) {
        if (!(error instanceof KeefastError)) throw error;
      }
      if (!filled) await openOrPopup("generate");
      return;
    }
    case MENU_IDS.fillCard: {
      // A Card is never auto-filled: always open the payment Command palette (ADR 0010).
      await openOrPopup("payment", { frame: frameFromUrl(frameUrl) });
      return;
    }
    case MENU_IDS.copyUsername:
    case MENU_IDS.copyPassword:
    case MENU_IDS.copyTotp: {
      const copyField: CopyableField =
        menuItemId === MENU_IDS.copyUsername
          ? "username"
          : menuItemId === MENU_IDS.copyPassword
            ? "password"
            : "totp";
      let outcome: "copied" | "choose" | "nothing" = "choose";
      try {
        outcome = await deps.companion.copy(tab, copyField);
      } catch (error) {
        if (!(error instanceof KeefastError)) throw error;
      }
      if (outcome === "choose") await openOrPopup("copy", { copyField });
      else await deps.showCopied(tab, outcome === "copied");
      return;
    }
  }
}
