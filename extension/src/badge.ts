// The toolbar button's badge and title: keefast's status, the same in every tab, and for a moment
// in one tab whether keefast copied what the context menu asked. They say nothing about any
// site, and need no access to pages (ADR 0007).
import type { Status } from "./keefast";

/** The toolbar button, as `browser.action` gives it in Chromium and Firefox alike. */
export interface ToolbarAction {
  setBadgeText(details: { text?: string; tabId?: number }): Promise<void>;
  setBadgeBackgroundColor(details: { color: string; tabId?: number }): Promise<void>;
  setTitle(details: { title: string; tabId?: number }): Promise<void>;
}

/**
 * The colour of every status badge. One colour, so the colour a copy's result leaves on its tab
 * is right whatever the status becomes: Chromium can't take a tab's colour back.
 */
export const STATUS_COLOR = "#52525b";

/** What the button shows for each status: nothing on it once keefast can fill. */
export const STATUS_LOOKS: Record<Status, { text: string; title: string }> = {
  paired: { text: "", title: "keefast: ready to fill sign-in forms" },
  unpaired: { text: "!", title: "keefast: pair this browser to fill sign-in forms" },
  locked: { text: "lock", title: "keefast is locked: unlock it in keefast" },
  "not-running": { text: "off", title: "keefast isn't running" },
};

/** Shows `status` on the toolbar button in every tab. */
export async function showStatus(action: ToolbarAction, status: Status): Promise<void> {
  const { text, title } = STATUS_LOOKS[status];
  await Promise.all([
    action.setBadgeBackgroundColor({ color: STATUS_COLOR }),
    action.setBadgeText({ text }),
    action.setTitle({ title }),
  ]).catch(() => {});
}

/**
 * Shows on the toolbar button in `tab`, for `ms`, whether keefast copied what was asked; then the
 * tab shows the status again, whatever it has become meanwhile.
 */
export async function showCopied(
  action: ToolbarAction,
  tab: number,
  copied: boolean,
  ms: number,
): Promise<void> {
  await action
    .setBadgeBackgroundColor({ tabId: tab, color: copied ? "#15803d" : "#b91c1c" })
    .catch(() => {});
  await action.setBadgeText({ tabId: tab, text: copied ? "✓" : "✕" }).catch(() => {});
  setTimeout(() => {
    // Null takes the tab's own text away, so it shows the status's (Chromium and Firefox both).
    action.setBadgeText({ tabId: tab, text: null as unknown as string }).catch(() => {});
    action.setBadgeBackgroundColor({ tabId: tab, color: STATUS_COLOR }).catch(() => {});
  }, ms);
}
