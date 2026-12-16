// What the extension keeps in its storage, which only its own pages and service worker read:
// pages' scripts never do (ADR 0007). It holds no secrets (ADR 0001).
import { storage } from "wxt/utils/storage";
import type { Pairing } from "./keefast";

/** The extension's Pairings with Vaults. */
export const pairings = storage.defineItem<Pairing[]>("local:pairings", { fallback: [] });

/** The origins whose sign-in fields the user asked keefast not to show its icon in. */
export const hiddenSites = storage.defineItem<string[]>("local:hiddenSites", { fallback: [] });

/** Whether filling an Entry found by the palette's search adds the site to the Entry's URLs. */
export const addSiteOnPick = storage.defineItem<boolean>("local:addSiteOnPick", {
  fallback: true,
});

/** Each site origin's Main Entry, by Entry UUID: machine-local, holding no secrets (ADR 0007). */
export const siteDefaults = storage.defineItem<Record<string, string>>("local:siteDefaults", {
  fallback: {},
});

/** Whether picking an Entry on a site with several automatically makes it the site's Main Entry. */
export const autoSetMainOnPick = storage.defineItem<boolean>("local:autoSetMainOnPick", {
  fallback: true,
});

/**
 * Whether a Field icon shows only while the user is in its field, rather than in every field
 * keefast fills: for pages where it would cover the site's own icons.
 */
export const fieldIconsOnFocus = storage.defineItem<boolean>("local:fieldIconsOnFocus", {
  fallback: false,
});

/**
 * Whether keefast copies an Entry's TOTP code right after filling its login on a page with no
 * 2FA field yet, for the site's next step. Off until the user turns it on: it replaces what the
 * user had on the clipboard, unasked. keefast copies it itself, clears it after its wait and keeps
 * it out of clipboard history (ADR 0004).
 */
export const copyTotpOnFill = storage.defineItem<boolean>("local:copyTotpOnFill", {
  fallback: false,
});

/**
 * The permission keefast's icons in sign-in fields need: their script runs in every page as it
 * loads, so it is asked for only when the user turns them on.
 */
export const ALL_SITES = { origins: ["<all_urls>"] };

/** The script that shows keefast's icons in sign-in fields, as registered with the browser. */
export const FIELDS_SCRIPT = { id: "fields", file: "/fields.js" } as const;
