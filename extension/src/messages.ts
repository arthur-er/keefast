// What the popup and the command palette ask the service worker, and its answers; what pages
// tell and ask it; and what it tells pages.
import type { SubmittedLogin } from "./capture";
import type { EntrySummary, PageEntries } from "./companion";
import type { CopyableField, FailureReason, FoundEntry, PairingStatus, Status } from "./keefast";
import type { FillPart } from "./target-fill";

/** What the popup asks. */
export type Request =
  | { type: "status" }
  | { type: "pair" }
  /** The tab's site's Entries; with `refresh`, asked of keefast again rather than reused. */
  | { type: "entries"; tab: number; refresh?: boolean }
  | { type: "fill"; tab: number; uuid: string }
  /** Searches the paired Vaults, for the tab's site or, on a tab with none, for no site. */
  | { type: "search"; tab: number; query: string }
  /** Fills an Entry the search found into the tab's sign-in form: the pick is an Access decision. */
  | { type: "fill-found"; tab: number; uuid: string }
  /**
   * Has keefast copy a field of an Entry listed for the tab's site, or with `found`, of one the
   * search found, naming no site.
   */
  | { type: "copy"; tab: number; uuid: string; field: CopyableField; found?: boolean }
  /** A password from keefast's generator, on any tab. */
  | { type: "generate"; tab: number }
  | { type: "fill-generated"; tab: number }
  /** Has keefast copy a password its generator just made, and clear it after its wait. */
  | { type: "copy-generated"; password: string }
  /** The Entries with a Card matching `query`, all of them for an empty one, for the tab's site. */
  | { type: "cards"; tab: number; query: string }
  /** Fills the Card of the Entry `uuid` the user picked into the tab's payment fields. */
  | { type: "fill-card"; tab: number; uuid: string }
  /** Shows keefast in the sign-in fields of the tab's site again, after the user hid it. */
  | { type: "show-on-site"; tab: number }
  /** Pins `uuid` as the tab's site's Main Entry, or clears it when `null`. */
  | { type: "set-main"; tab: number; uuid: string | null }
  /** Has keefast lock every Vault: the user clicked Lock Vaults. */
  | { type: "lock" }
  /** Brings keefast's window to the front: the user clicked Open keefast. */
  | { type: "open-app" };

export type Answer<T> = { ok: true; value: T } | { ok: false; reason: FailureReason };

export interface Answers {
  status: PairingStatus;
  pair: null;
  /** None when the extension can't fill the page. */
  entries: PageEntries | null;
  fill: boolean;
  search: FoundEntry[];
  "fill-found": boolean;
  copy: boolean;
  /** The password keefast's generator made. */
  generate: string | null;
  "fill-generated": boolean;
  "copy-generated": boolean;
  /** None when the extension can't fill the page. */
  cards: FoundEntry[] | null;
  "fill-card": boolean;
  "show-on-site": null;
  "set-main": null;
  lock: null;
  "open-app": null;
}

/**
 * What the service worker tells the popup, if it is open, unasked: keefast's status changed. Sent
 * to the extension's own pages only, never to a page's scripts.
 */
export type PopupMessage = { type: "status-changed"; status: Status };

/** What the command palette is open for: Entries, a new password, a Card, or copying a field. */
export type PaletteMode = "entries" | "generate" | "payment" | "copy";

/** The modes the user can switch the palette between. */
export type SwitchableMode = Exclude<PaletteMode, "copy">;

/** What the command palette asks, for the tab it was opened in. */
export type PaletteRequest =
  | { type: "open" }
  | { type: "search"; query: string }
  /**
   * Fills an Entry listed for the site, or with `found`, one the search found: only its `part`
   * when given, else what the palette was opened for.
   */
  | { type: "fill"; uuid: string; found: boolean; part?: FillPart }
  /**
   * Copies a field of a site Entry or a searched Entry on keefast's side: `field` when given,
   * else the one the palette was opened to copy.
   */
  | { type: "copy"; uuid: string; found: boolean; field?: CopyableField }
  /** Switches the palette to Entries, a new password or a Card, as the user chose in it. */
  | { type: "switch"; mode: SwitchableMode }
  /** Pins `uuid` as the site's Main Entry, or clears it when `null`. */
  | { type: "set-main"; uuid: string | null }
  /** A new password, with the length or symbols the user chose in the palette, if they did. */
  | { type: "generate"; length?: number; symbols?: boolean }
  | { type: "fill-generated" }
  /** Has keefast copy a password its generator just made, and clear it after its wait. */
  | { type: "copy-generated"; password: string }
  /** The Entries with a Card matching `query`; all of them for an empty one. */
  | { type: "cards"; query: string }
  /** Fills the Card of the Entry `uuid` into the page's payment fields. */
  | { type: "fill-card"; uuid: string }
  /** Stops showing keefast in the site's sign-in fields, and closes the palette. */
  | { type: "hide-site" }
  | { type: "close" };

/** What the palette shows first. */
export interface PaletteStart {
  mode: PaletteMode;
  /** The host of the site the palette fills. */
  site: string;
  /** The site's Entries, when open for them. */
  entries: EntrySummary[];
  /** The UUID of the site's remembered Main Entry, if set and present in `entries`. */
  mainEntry?: string;
  /** Which field to fill when opened from a partial-fill context menu item. */
  fillPart?: FillPart;
  /** Which field to copy when `mode` is `"copy"`. */
  copyField?: CopyableField;
  /**
   * For a Card, the host of the frame the payment fields are in, when it isn't the site's: the
   * Card's values go there too.
   */
  frame?: string;
}

export interface PaletteAnswers {
  open: PaletteStart;
  search: FoundEntry[];
  fill: boolean;
  copy: boolean;
  "set-main": null;
  generate: string;
  "fill-generated": boolean;
  "copy-generated": boolean;
  switch: PaletteStart;
  cards: FoundEntry[];
  "fill-card": boolean;
  "hide-site": null;
  close: null;
}

/** A palette's request, with the token that proves keefast opened that palette. */
export interface PaletteMessage {
  type: "palette";
  token: string;
  request: PaletteRequest;
}

/** The kinds of field keefast shows its icon in. */
export type FieldKind = "login" | "totp" | "new-password" | "payment";

/** What clicking keefast's icon in a field did. */
export type FieldClickAnswer =
  /** Filled the site's only Entry. */
  | { kind: "filled" }
  /** Opened the command palette. */
  | { kind: "palette" }
  /** Did nothing: keefast can't fill the page, or isn't ready, as `status` says. */
  | { kind: "unavailable"; status: Exclude<Status, "paired"> | "failed" };

/**
 * What the scripts in a page tell and ask the service worker. Those in a page's frames show
 * keefast in sign-in, 2FA and payment fields, not new password fields: they ask whether to
 * (`fields-start`), say a field's icon was clicked, tell what the user submits there, and
 * connect.
 */
export type PageMessage =
  /** A login the user submitted, in a page the user filled or with the Field icons on. */
  | { type: "submitted"; login: SubmittedLogin; submitUrl?: string }
  /** The username a sign-in's first step submitted alone, for its password step. */
  | { type: "username-step"; username: string }
  /** Whether to show keefast in the page's sign-in fields: the user may have hidden it. */
  | { type: "fields-start" }
  /** The user clicked keefast's icon in a field; `choose` opens the Command palette directly. */
  | { type: "field-click"; field: FieldKind; choose?: boolean }
  /** The user asked, from a field's icon, to connect the browser to keefast. */
  | { type: "connect" }
  /** The user clicked Open keefast in a field icon's tooltip, keefast being locked. */
  | { type: "open-app" };

/** Whether to show keefast in a page's fields, and how. */
export interface FieldsStart {
  /** False when the user hid keefast on the site. */
  show: boolean;
  /** Shows a field's icon only while the user is in the field. */
  onlyOnFocus: boolean;
}

export interface PageAnswers {
  submitted: null;
  "username-step": null;
  "fields-start": FieldsStart;
  "field-click": FieldClickAnswer;
  connect: Answer<null>;
  "open-app": Answer<null>;
}

/** What the service worker tells a page's top frame. */
export type TabMessage =
  /** Frames the command palette at `url` over the page. */
  | { type: "open-palette"; url: string }
  | { type: "close-palette" }
  /** Removes keefast's icons from the page's fields: the user hid keefast on the site. */
  | { type: "hide-fields" }
  /**
   * keefast unlocked: the frame's Field icon tooltip that said it was locked does again what the
   * user clicked the icon for. Sent only to the frame the tooltip was shown in.
   */
  | { type: "retry-field" };
