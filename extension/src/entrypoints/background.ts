// The service worker: it holds the connection to keefast, answers the popup, the command
// palette, keefast's icons in sign-in and payment fields and the shortcut, and offers keefast the
// logins submitted in pages. Pages get keefast's icons, and have the logins submitted there
// watched, only once the user turns them on (ADR 0007); otherwise nothing runs in pages until
// the user asks to fill one. A login form in a frame is filled in that frame, with the Entries
// keefast gives for the frame's own site. keefast's status shows on the toolbar button, kept
// live by keefast's news of Vaults locking and unlocking. Besides the fill shortcut, keyboard
// commands the user binds open the palette, fill a TOTP code, a new password or a Card.
import { browser, type Browser } from "wxt/browser";
import { defineBackground } from "wxt/utils/define-background";
import {
  type ChosenFrame,
  Companion,
  type PaymentFrame,
  type SiteDefaultsStore,
  type Tabs,
} from "../companion";
import { showCopied as showCopiedOn, showStatus } from "../badge";
import { handleKeyboardCommand, isKeyboardCommand } from "../commands";
import {
  CONTEXT_MENU_ITEMS,
  MENU_IDS,
  type OpenPaletteOptions,
  handleContextMenuClick,
} from "../context-menu";
import { type Credentials, isPaymentShortcut } from "../forms";
import {
  type CopyableField,
  HOST_NAME,
  KeefastClient,
  KeefastError,
  type NativePort,
} from "../keefast";
import { LiveStatus } from "../live-status";
import type { CardValues } from "../payment";
import type {
  Answer,
  Answers,
  FieldClickAnswer,
  FieldKind,
  PageAnswers,
  PageMessage,
  PaletteAnswers,
  PaletteMessage,
  PaletteMode,
  PaletteRequest,
  PaletteStart,
  PopupMessage,
  Request,
  TabMessage,
} from "../messages";
import {
  ALL_SITES,
  FIELDS_SCRIPT,
  addSiteOnPick,
  autoSetMainOnPick,
  fieldIconsOnFocus,
  copyTotpOnFill,
  hiddenSites,
  pairings,
  siteDefaults,
} from "../settings";
import type { FillPart } from "../target-fill";

type MessageSender = Browser.runtime.MessageSender;

/** The page script, which finds and fills a page's fields, and frames the command palette. */
const PAGE_SCRIPT = "/page.js";
/** The script that finds and fills payment fields, in the page and its frames. */
const PAYMENT_SCRIPT = "/payment.js";
const PALETTE_PAGE = "palette.html";

function connectNative(): NativePort {
  const port = browser.runtime.connectNative(HOST_NAME);
  return {
    postMessage: (message) => port.postMessage(message),
    onMessage: (listener) => port.onMessage.addListener(listener),
    onDisconnect: (listener) =>
      port.onDisconnect.addListener(() => {
        // Reading the error marks it handled: a host that isn't installed is expected.
        void browser.runtime.lastError;
        listener();
      }),
    disconnect: () => port.disconnect(),
  };
}

const pairingStore = {
  load: () => pairings.getValue(),
  save: (value: Parameters<typeof pairings.setValue>[0]) => pairings.setValue(value),
};

const siteDefaultsStore: SiteDefaultsStore = {
  async get(origin) {
    return (await siteDefaults.getValue())[origin];
  },
  async set(origin, uuid) {
    const current = await siteDefaults.getValue();
    await siteDefaults.setValue({ ...current, [origin]: uuid });
  },
  async clear(origin) {
    const current = await siteDefaults.getValue();
    if (!(origin in current)) return;
    const next = { ...current };
    delete next[origin];
    await siteDefaults.setValue(next);
  },
  autoSetOnPick: () => autoSetMainOnPick.getValue(),
};

/**
 * The frame of each tab whose login form the user is filling, when it isn't the page's: a
 * sign-in or 2FA form in a frame, as some sites sign in through. Its site is the frame's own,
 * so keefast gives the Entries for that site, and they are filled only there.
 */
const loginFrames = new Map<number, number>();

/** Fills the page in `tab` from now on, or its frame `frameId`. */
function fillInFrame(tab: number, frameId: number | undefined): void {
  if (frameId === undefined || frameId === 0) loginFrames.delete(tab);
  else loginFrames.set(tab, frameId);
}

/**
 * Runs `func` in the tab's top frame, or the frame whose login form the user is filling, with
 * the page script injected first.
 */
async function inPage<Args extends unknown[], T>(
  tab: number,
  func: (...args: Args) => T,
  args: Args,
) {
  const frameId = loginFrames.get(tab);
  const target = frameId === undefined ? { tabId: tab } : { tabId: tab, frameIds: [frameId] };
  await browser.scripting.executeScript({ target, files: [PAGE_SCRIPT] });
  const [result] = await browser.scripting.executeScript({ target, func, args });
  return result?.result as Awaited<T> | undefined;
}

/**
 * The frame of the tab the user is in a sign-in or 2FA field of, when it isn't the page: the
 * page's focus is on the frame, and the frame's on such a field, not a payment provider's. None
 * when the extension may not read the tab's frames, as without the Field icons on.
 */
async function focusedLoginFrame(tab: number): Promise<number | undefined> {
  try {
    const results = await browser.scripting.executeScript({
      target: { tabId: tab, allFrames: true },
      func: () => {
        let active = document.activeElement;
        while (active?.shadowRoot?.activeElement) active = active.shadowRoot.activeElement;
        const name = active?.localName;
        const input = name === "input" ? (active as HTMLInputElement) : undefined;
        const marks = `${input?.getAttribute("autocomplete") ?? ""}`.toLowerCase();
        const signIn =
          input !== undefined &&
          !marks.includes("cc-") &&
          (input.type === "password" ||
            input.type === "email" ||
            /username|current-password|one-time-code/.test(marks) ||
            (["text", "tel", "number"].includes(input.type) &&
              /user|login|e-?mail|identifier|account|otp|totp|2fa|mfa|code/i.test(
                `${input.name} ${input.id}`,
              )));
        return {
          protocol: location.protocol,
          onFrame: name === "iframe" || name === "frame",
          inField: signIn,
        };
      },
    });
    const top = results.find(({ frameId }) => frameId === 0);
    if (!top?.result?.onFrame) return undefined;
    const inFields = results.filter(
      ({ frameId, result }) =>
        frameId !== 0 &&
        result?.inField &&
        (result.protocol === "https:" || result.protocol === "http:"),
    );
    // A frame in a frame has its own frame focused too: the one in a field is the one.
    return inFields.length === 1 ? inFields[0]!.frameId : undefined;
  } catch {
    return undefined;
  }
}

/** Runs a fill in the tab's page, and says whether it filled anything. */
async function fillIn<Args extends unknown[]>(
  tab: number,
  func: (...args: Args) => boolean,
  args: Args,
): Promise<boolean> {
  try {
    return (await inPage(tab, func, args)) === true;
  } catch {
    return false;
  }
}

const tabs: Tabs = {
  async inspect(tab) {
    try {
      return (await inPage(tab, () => globalThis.keefast?.inspect(), [])) ?? undefined;
    } catch {
      // The browser's own pages, and pages the user didn't open the popup on, can't be filled.
      return undefined;
    }
  },
  fill(tab, origin, credentials) {
    return fillIn(
      tab,
      (origin, credentials) => globalThis.keefast?.fill(origin, credentials) ?? false,
      [origin, credentials] as [string, Credentials],
    );
  },
  fillNewPassword(tab, origin, password) {
    return fillIn(
      tab,
      (origin, password) => globalThis.keefast?.fillNewPassword(origin, password) ?? false,
      [origin, password] as [string, string],
    );
  },
  fillPart(tab, origin, part, value) {
    return fillIn(
      tab,
      (origin, part, value) => globalThis.keefast?.fillPart(origin, part, value) ?? false,
      [origin, part, value] as [string, Exclude<FillPart, "login">, string],
    );
  },
  fillNewPasswordTargeted(tab, origin, password) {
    return fillIn(
      tab,
      (origin, password) => globalThis.keefast?.fillNewPasswordTargeted(origin, password) ?? false,
      [origin, password] as [string, string],
    );
  },
  async paymentFrames(tab) {
    // Every frame the extension may read: with keefast in fields on, the frames of every origin;
    // otherwise, the page alone, as the user opened it.
    const inject = async (allFrames: boolean) => {
      await browser.scripting.executeScript({ target: { tabId: tab, allFrames }, files: [PAYMENT_SCRIPT] });
      return browser.scripting.executeScript({
        target: { tabId: tab, allFrames },
        func: () => globalThis.keefastPayment?.inspect(),
      });
    };
    const results = await inject(true).catch(() => inject(false).catch(() => []));
    return results.flatMap(({ documentId, frameId, result }): PaymentFrame[] =>
      result && documentId ? [{ documentId, frameId, ...result }] : [],
    );
  },
  async fillPayment(tab, frame, values) {
    try {
      // Only the document found: a frame that navigated since is another document.
      const [result] = await browser.scripting.executeScript({
        target: { tabId: tab, documentIds: [frame.documentId] },
        func: (origin: string, values: CardValues) =>
          globalThis.keefastPayment?.fill(origin, values) ?? false,
        args: [frame.origin, values],
      });
      return result?.result === true;
    } catch {
      return false;
    }
  },
};

const client = new KeefastClient(connectNative, pairingStore);
const companion = new Companion(client, tabs, siteDefaultsStore, {
  copyTotpOnFill: () => copyTotpOnFill.getValue(),
});

/** Remembers the input the user right-clicked in `tab`, before the palette takes focus. */
async function captureTarget(tab: number): Promise<void> {
  await inPage(tab, () => globalThis.keefast?.captureTarget(), []).catch(() => {});
}

/** How long the toolbar button shows whether keefast copied. */
const SHOW_COPIED_MS = 2000;

/**
 * Shows on the toolbar button in `tab`, for a moment, whether keefast copied what was asked, then
 * keefast's status again.
 */
function showCopied(tab: number, copied: boolean): Promise<void> {
  return showCopiedOn(browser.action, tab, copied, SHOW_COPIED_MS);
}

/**
 * The frames of each tab whose Field icon tooltip says keefast is locked, to retry what the user
 * clicked the icon for once it unlocks.
 */
const waitingForUnlock = new Map<number, Set<number>>();

const liveStatus = new LiveStatus(client, {
  show(status) {
    void showStatus(browser.action, status);
    // The popup, if open, refreshes; with none open, there is no one to tell.
    const message: PopupMessage = { type: "status-changed", status };
    browser.runtime.sendMessage(message).catch(() => {});
  },
  forget: () => companion.forgetAll(),
  ready() {
    for (const [tab, frames] of waitingForUnlock) {
      for (const frameId of frames) {
        const message: TabMessage = { type: "retry-field" };
        browser.tabs.sendMessage(tab, message, { frameId }).catch(() => {});
      }
    }
    waitingForUnlock.clear();
  },
});

/** A command palette open in a tab, which only its token opens to. */
interface OpenPalette {
  token: string;
  mode: PaletteMode;
  /** The site it fills: the page's, or the login frame's. */
  origin: string;
  /** The frame whose login form it fills, when it isn't the page's. */
  loginFrame?: number;
  /** For a Card, the frame the user clicked keefast's icon in, when it isn't the page. */
  frame?: ChosenFrame;
  /** When opened from a partial-fill context menu item. */
  fillPart?: FillPart;
  /** When opened to copy a field from the context menu. */
  copyField?: CopyableField;
}

/** The palette open in each tab: one at most. */
const palettes = new Map<number, OpenPalette>();

/** Tells the tab's page; hiding keefast's icons, its frames too. */
function tell(tab: number, message: TabMessage): Promise<void> {
  const options = message.type === "hide-fields" ? {} : { frameId: 0 };
  return browser.tabs
    .sendMessage(tab, message, options)
    .then(() => {})
    .catch(() => {});
}

/**
 * Opens the command palette over the page in `tab`; says whether it could. For a Card, `frame`
 * is the frame of another origin the user clicked keefast's icon or context menu in.
 */
async function openPalette(
  tab: number,
  mode: PaletteMode,
  options?: OpenPaletteOptions,
): Promise<boolean> {
  const page = await tabs.inspect(tab);
  if (!page) return false;
  const loginFrame = loginFrames.get(tab);
  if (loginFrame !== undefined) {
    // The palette opens over the page, whose script frames it.
    await browser.scripting
      .executeScript({ target: { tabId: tab }, files: [PAGE_SCRIPT] })
      .catch(() => {});
  }
  const bytes = crypto.getRandomValues(new Uint8Array(16));
  const token = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  const frame = options?.frame;
  const other = frame && frame.origin !== page.origin ? frame : undefined;
  palettes.set(tab, {
    token,
    mode,
    origin: page.origin,
    loginFrame,
    frame: other,
    fillPart: options?.fillPart,
    copyField: options?.copyField,
  });
  const url = `${browser.runtime.getURL(`/${PALETTE_PAGE}`)}#${token}`;
  await tell(tab, { type: "open-palette", url });
  return true;
}

function closePalette(tab: number): Promise<void> {
  palettes.delete(tab);
  return tell(tab, { type: "close-palette" });
}

async function answer(request: Request): Promise<Answers[Request["type"]]> {
  switch (request.type) {
    case "status":
      return client.pairingStatus();
    case "pair":
      await client.pair();
      return null;
    case "entries":
      // The popup fills the login form the user was in, in a frame too.
      fillInFrame(request.tab, await focusedLoginFrame(request.tab));
      return (
        (await companion.entries(request.tab, request.refresh ? { refresh: true } : undefined)) ??
        null
      );
    case "fill":
      return companion.fill(request.tab, request.uuid);
    case "search":
      return companion.find(request.tab, request.query);
    case "fill-found":
      return companion.fillPicked(request.tab, request.uuid, await addSiteOnPick.getValue());
    case "copy":
      return request.found
        ? companion.copyFound(request.uuid, request.field)
        : companion.copyForSite(request.tab, request.uuid, request.field);
    case "generate":
      return companion.generateAnywhere(request.tab);
    case "fill-generated":
      return companion.fillGenerated(request.tab);
    case "copy-generated":
      return companion.copyGenerated(request.password);
    case "cards":
      return (await companion.cards(request.tab, request.query)) ?? null;
    case "fill-card":
      // The user picked the Card in the popup: the page's own payment fields get it (ADR 0010).
      return companion.fillCard(request.tab, request.uuid);
    case "show-on-site":
      await showOnSite(request.tab);
      return null;
    case "set-main":
      await companion.setMainEntry(request.tab, request.uuid);
      return null;
    case "lock":
      await client.lockVaults();
      return null;
    case "open-app":
      await client.focusApp();
      return null;
  }
}

/** Shows keefast's icons in the tab's sign-in fields now, and on its site from now on. */
async function showOnSite(tab: number): Promise<void> {
  const { url } = await browser.tabs.get(tab);
  if (!url) return;
  const origin = new URL(url).origin;
  await hiddenSites.setValue((await hiddenSites.getValue()).filter((site) => site !== origin));
  if (!(await browser.permissions.contains(ALL_SITES))) return;
  await browser.scripting
    .executeScript({ target: { tabId: tab, allFrames: true }, files: [FIELDS_SCRIPT.file] })
    .catch(() => {});
}

/** Injects the Field icons script into every open http(s) tab and its frames. */
async function injectFieldsInOpenTabs(): Promise<void> {
  if (!(await browser.permissions.contains(ALL_SITES))) return;
  const openTabs = await browser.tabs.query({});
  await Promise.all(
    openTabs.map(async (tab) => {
      if (tab.id === undefined || !tab.url) return;
      let protocol: string;
      try {
        protocol = new URL(tab.url).protocol;
      } catch {
        return;
      }
      if (protocol !== "https:" && protocol !== "http:") return;
      await browser.scripting
        .executeScript({ target: { tabId: tab.id, allFrames: true }, files: [FIELDS_SCRIPT.file] })
        .catch(() => {});
    }),
  );
}

/** Removes Field icons from every open tab and its frames after `<all_urls>` is revoked. */
async function hideFieldsInOpenTabs(): Promise<void> {
  const openTabs = await browser.tabs.query({});
  await Promise.all(
    openTabs.map((tab) =>
      tab.id !== undefined ? tell(tab.id, { type: "hide-fields" }) : Promise.resolve(),
    ),
  );
}

/** What the palette shows first, or after the user switched it to another mode. */
async function paletteStart(tab: number, palette: OpenPalette): Promise<PaletteStart> {
  let listed;
  if (palette.mode === "entries") {
    const filter =
      palette.fillPart === "totp"
        ? "totp"
        : palette.fillPart === "username" || palette.fillPart === "password"
          ? "all"
          : undefined;
    listed = await companion.entries(tab, filter ? { filter } : undefined);
  } else if (palette.mode === "copy") {
    listed = await companion.entries(tab, {
      filter: palette.copyField === "totp" ? "totp" : "all",
    });
  }
  return {
    mode: palette.mode,
    site: new URL(palette.origin).host,
    entries: listed?.entries ?? [],
    ...(listed?.mainEntry ? { mainEntry: listed.mainEntry } : {}),
    ...(palette.fillPart ? { fillPart: palette.fillPart } : {}),
    ...(palette.copyField ? { copyField: palette.copyField } : {}),
    frame: palette.frame && new URL(palette.frame.origin).host,
  };
}

async function answerPalette(
  tab: number,
  palette: OpenPalette,
  request: PaletteRequest,
): Promise<PaletteAnswers[PaletteRequest["type"]]> {
  switch (request.type) {
    case "open":
      return paletteStart(tab, palette);
    case "switch":
      // Only to what the palette's own tabs offer: copying is opened from the context menu.
      if (!["entries", "generate", "payment"].includes(request.mode)) {
        throw new KeefastError("failed", "The palette can't switch to that");
      }
      palette.mode = request.mode;
      // What the palette was opened for from the context menu no longer applies.
      palette.fillPart = undefined;
      palette.copyField = undefined;
      return paletteStart(tab, palette);
    case "cards":
      return (await companion.cards(tab, request.query)) ?? [];
    case "fill-card": {
      if (palette.mode !== "payment") return false;
      const filled = await companion.fillCard(tab, request.uuid, palette.frame);
      if (filled) await closePalette(tab);
      return filled;
    }
    case "search":
      return (await companion.search(tab, request.query)) ?? [];
    case "fill": {
      const part = request.part ?? palette.fillPart;
      const filled = request.found
        ? await companion.fillPicked(
            tab,
            request.uuid,
            await addSiteOnPick.getValue(),
            part ? { part } : undefined,
          )
        : await companion.fill(tab, request.uuid, part ? { part } : undefined);
      if (filled) await closePalette(tab);
      return filled;
    }
    case "copy": {
      const field = request.field ?? (palette.mode === "copy" ? palette.copyField : undefined);
      if (!field) return false;
      const copied = request.found
        ? await companion.copyPicked(tab, request.uuid, field, await addSiteOnPick.getValue())
        : await companion.copyListed(tab, request.uuid, field);
      if (copied) await closePalette(tab);
      return copied;
    }
    case "set-main": {
      await companion.setMainEntry(tab, request.uuid, palette.origin);
      return null;
    }
    case "generate": {
      const password = await companion.generate(tab, {
        ...(typeof request.length === "number" ? { length: request.length } : {}),
        ...(typeof request.symbols === "boolean" ? { symbols: request.symbols } : {}),
      });
      if (password === undefined) throw new KeefastError("failed", "The page can't be filled");
      return password;
    }
    case "fill-generated": {
      const filled = await companion.fillGenerated(tab);
      if (filled) await closePalette(tab);
      return filled;
    }
    case "copy-generated":
      return companion.copyGenerated(request.password);
    case "hide-site": {
      const sites = await hiddenSites.getValue();
      if (!sites.includes(palette.origin)) await hiddenSites.setValue([...sites, palette.origin]);
      await tell(tab, { type: "hide-fields" });
      await closePalette(tab);
      return null;
    }
    case "close":
      await closePalette(tab);
      return null;
  }
}

/**
 * What clicking keefast's icon in a field does: fills the site's only Entry or remembered
 * Main Entry (unless `choose` is set, as on Shift+click), or opens the palette to pick one,
 * or to generate a new password; or, when keefast isn't ready, nothing, for the field to say
 * why. A payment field's always opens the palette, never filling a Card the user didn't pick:
 * `frame` is the one it was clicked in.
 */
async function fieldClick(
  tab: number,
  field: FieldKind,
  frame: ChosenFrame & { frameId: number },
  choose = false,
): Promise<FieldClickAnswer> {
  const status = await client.status().catch(() => "failed" as const);
  if (status !== "paired") return { kind: "unavailable", status };
  // A sign-in or 2FA field in a frame is filled there, with the frame's site's Entries. A Card
  // fills the page and the frame clicked in (ADR 0010).
  fillInFrame(tab, field === "login" || field === "totp" ? frame.frameId : undefined);
  if (field === "payment") {
    const opened = await openPalette(tab, "payment", { frame });
    return opened ? { kind: "palette" } : { kind: "unavailable", status: "failed" };
  }
  if (!choose && field !== "new-password" && (await companion.shortcut(tab)) === "filled") {
    return { kind: "filled" };
  }
  const opened = await openPalette(tab, field === "new-password" ? "generate" : "entries");
  return opened ? { kind: "palette" } : { kind: "unavailable", status: "failed" };
}

/**
 * Answers a page's script: `url` is the document it runs in, the page's or a frame's, and `top`
 * the page's.
 */
async function answerPage(
  message: PageMessage,
  tab: number,
  url: URL,
  top: string | undefined,
  frameId: number,
): Promise<PageAnswers[PageMessage["type"]]> {
  switch (message.type) {
    case "submitted": {
      // The browser says which site the login was submitted on, not the page: in a frame, the
      // frame's. Only the user's submitting tells keefast: nothing asks it the site's Entries.
      const page = { url: url.href, origin: url.origin, submitUrl: message.submitUrl };
      // When keefast is locked or not running, the login can't be saved: there's no one to ask.
      companion.submitted(tab, page, message.login).catch(() => {});
      return null;
    }
    case "username-step":
      // Kept here, in memory, for the password step: keefast is told nothing.
      companion.usernameStep(tab, url.origin, message.username);
      return null;
    case "fields-start": {
      // Hidden on the site, keefast is hidden in its frames too.
      const hidden = await hiddenSites.getValue();
      return {
        show: !hidden.includes(url.origin) && (top === undefined || !hidden.includes(top)),
        onlyOnFocus: await fieldIconsOnFocus.getValue(),
      };
    }
    case "field-click": {
      const answer = await fieldClick(
        tab,
        message.field,
        { url: url.href, origin: url.origin, frameId },
        message.choose === true,
      );
      if (answer.kind === "unavailable" && answer.status === "locked") {
        waitingForUnlock.set(tab, (waitingForUnlock.get(tab) ?? new Set()).add(frameId));
      }
      return answer;
    }
    case "open-app":
      try {
        await client.focusApp();
        return { ok: true, value: null };
      } catch (error) {
        return { ok: false, reason: error instanceof KeefastError ? error.reason : "failed" };
      }
    case "connect":
      try {
        await client.pair();
        return { ok: true, value: null };
      } catch (error) {
        return { ok: false, reason: error instanceof KeefastError ? error.reason : "failed" };
      }
  }
}

function isPageMessage(message: unknown): message is PageMessage {
  if (typeof message !== "object" || message === null) return false;
  const { type } = message as { type?: unknown };
  switch (type) {
    case "submitted": {
      const { login, submitUrl } = message as Partial<Extract<PageMessage, { type: "submitted" }>>;
      return (
        typeof login === "object" &&
        login !== null &&
        typeof login.username === "string" &&
        typeof login.password === "string" &&
        (login.current === undefined || typeof login.current === "string") &&
        (submitUrl === undefined || typeof submitUrl === "string")
      );
    }
    case "username-step": {
      const { username } = message as { username?: unknown };
      return typeof username === "string" && username !== "" && username.length <= 512;
    }
    case "field-click": {
      const { field, choose } = message as { field?: unknown; choose?: unknown };
      return (
        (field === "login" || field === "totp" || field === "new-password" || field === "payment") &&
        (choose === undefined || typeof choose === "boolean")
      );
    }
    case "fields-start":
    case "connect":
    case "open-app":
      return true;
    default:
      return false;
  }
}

/**
 * Whether a page's frame may say this: what keefast's icons in sign-in, 2FA and payment fields
 * say, and what the user submits there, which is offered for the frame's own site.
 */
function fromFrame(message: PageMessage): boolean {
  return message.type !== "field-click" || message.field !== "new-password";
}

function isPaletteMessage(message: unknown): message is PaletteMessage {
  if (typeof message !== "object" || message === null) return false;
  const { type, token, request } = message as Partial<PaletteMessage>;
  return (
    type === "palette" &&
    typeof token === "string" &&
    typeof request === "object" &&
    request !== null
  );
}

/** Answers with `value`, or the reason it failed. */
function respondWith(promise: Promise<unknown>, respond: (answer: Answer<unknown>) => void) {
  promise.then(
    (value) => respond({ ok: true, value }),
    (error: unknown) =>
      respond({ ok: false, reason: error instanceof KeefastError ? error.reason : "failed" }),
  );
}

function onMessage(
  message: unknown,
  sender: MessageSender,
  respond: (answer: unknown) => void,
): boolean {
  if (sender.id !== browser.runtime.id) return false;
  const tab = sender.tab?.id;
  if (tab === undefined) {
    // The popup.
    respondWith(answer(message as Request), respond);
    return true;
  }
  if (sender.url?.startsWith(browser.runtime.getURL(`/${PALETTE_PAGE}`))) {
    // A palette answers only for the one keefast opened in its tab.
    const palette = palettes.get(tab);
    if (!isPaletteMessage(message) || palette?.token !== message.token) return false;
    // It fills the login form it was opened for, in its frame too.
    if (palette.mode !== "payment") fillInFrame(tab, palette.loginFrame);
    respondWith(answerPalette(tab, palette, message.request), respond);
    return true;
  }
  if (!sender.url || !isPageMessage(message)) return false;
  const frameId = sender.frameId ?? 0;
  // In frames, keefast's icons show in no new password field.
  if (frameId !== 0 && !fromFrame(message)) return false;
  const url = new URL(sender.url);
  if (url.protocol !== "https:" && url.protocol !== "http:") return false;
  const top = sender.tab?.url ? new URL(sender.tab.url).origin : undefined;
  answerPage(message, tab, url, top, frameId).then(respond, () => respond(null));
  return true;
}

/**
 * Registers the script that shows keefast's icons in sign-in fields while the extension may
 * run in every page, and unregisters it when it may not.
 */
async function syncFieldsScript(): Promise<void> {
  const granted = await browser.permissions.contains(ALL_SITES);
  const registered = await browser.scripting.getRegisteredContentScripts({
    ids: [FIELDS_SCRIPT.id],
  });
  const script = {
    id: FIELDS_SCRIPT.id,
    // Relative to the extension root, as the manifest lists content scripts.
    js: [FIELDS_SCRIPT.file.slice(1)],
    matches: ALL_SITES.origins,
    // Payment fields are often in a payment provider's frame (ADR 0010).
    allFrames: true,
    runAt: "document_idle" as const,
    persistAcrossSessions: true,
  };
  if (granted && registered.length === 0) {
    await browser.scripting.registerContentScripts([script]);
  } else if (granted && registered[0]?.allFrames !== true) {
    // Registered by a version that showed the icons in pages alone.
    await browser.scripting.updateContentScripts([script]);
  } else if (!granted && registered.length > 0) {
    await browser.scripting.unregisterContentScripts({ ids: [FIELDS_SCRIPT.id] });
  }
}

/** Registers keefast's right-click context menu items (activeTab-safe, ADR 0007). */
async function syncContextMenus(): Promise<void> {
  await browser.contextMenus.removeAll().catch(() => {});
  for (const item of CONTEXT_MENU_ITEMS) {
    browser.contextMenus.create(item, () => {
      void browser.runtime.lastError;
    });
  }
}

export default defineBackground(() => {
  // Pages' scripts never read the extension's storage: Pairings live there. Firefox has no
  // `setAccessLevel`, and there the extension's own scripts in pages can read it too.
  void browser.storage.local.setAccessLevel?.({ accessLevel: "TRUSTED_CONTEXTS" });

  browser.runtime.onMessage.addListener(onMessage);

  browser.runtime.onInstalled.addListener(() => {
    void syncFieldsScript();
    void syncContextMenus();
  });
  browser.runtime.onStartup.addListener(() => {
    void syncFieldsScript();
    void syncContextMenus();
  });
  browser.permissions.onAdded.addListener(() => {
    void syncFieldsScript().then(() => injectFieldsInOpenTabs());
  });
  browser.permissions.onRemoved.addListener(() => {
    void syncFieldsScript().then(async () => {
      if (!(await browser.permissions.contains(ALL_SITES))) {
        await hideFieldsInOpenTabs();
      }
    });
  });

  browser.tabs.onRemoved.addListener((tab) => {
    palettes.delete(tab);
    loginFrames.delete(tab);
    waitingForUnlock.delete(tab);
    companion.navigated(tab);
  });
  browser.tabs.onUpdated.addListener((tab, change, info) => {
    // A page loading, not a script changing its address as single-page sites do between steps.
    if (change.status !== "loading") return;
    // The page went: its palette and its frames with it, and the first steps of sign-ins on
    // any other site.
    palettes.delete(tab);
    loginFrames.delete(tab);
    let origin: string | undefined;
    try {
      origin = new URL(change.url ?? info?.url ?? "").origin;
    } catch {
      origin = undefined;
    }
    companion.navigated(tab, origin);
  });

  // The toolbar button shows keefast's status from the start, and again after the browser
  // stopped and restarted the service worker, which forgets it. Asking connects to keefast, whose
  // news keeps it right from then on; a tab switch asks again while keefast couldn't say.
  void liveStatus.check();
  browser.tabs.onActivated.addListener(() => liveStatus.checkIfUnheard());

  browser.contextMenus.onClicked.addListener((info, tab) => {
    if (tab?.id === undefined || typeof info.menuItemId !== "string") return;
    // A sign-in form in a frame is filled there; a Card fills the page and the frame.
    fillInFrame(tab.id, info.menuItemId === MENU_IDS.fillCard ? undefined : info.frameId);
    void handleContextMenuClick(info.menuItemId, tab.id, info.frameUrl, {
      companion,
      status: () => client.status().catch(() => "failed" as const),
      captureTarget,
      openPalette,
      openPopup: () => browser.action.openPopup().catch(() => {}),
      showCopied,
    });
  });

  browser.commands.onCommand.addListener(async (command, tab) => {
    if (tab?.id === undefined || !isKeyboardCommand(command)) return;
    await handleKeyboardCommand(command, tab.id, {
      companion,
      status: () => client.status().catch(() => "failed" as const),
      openPalette,
      openPopup: () => browser.action.openPopup().catch(() => {}),
    });
  });

  browser.commands.onCommand.addListener(async (command, tab) => {
    if (command !== "fill" || tab?.id === undefined) return;
    // The login form the user is in, in a frame too.
    fillInFrame(tab.id, await focusedLoginFrame(tab.id));
    // A payment form gets the palette to pick a Card: a Card is never filled unpicked.
    let page = await tabs.inspect(tab.id);
    if (page && loginFrames.has(tab.id) && isPaymentShortcut(page.fields)) {
      // No sign-in in the frame after all: the page's form is.
      fillInFrame(tab.id, undefined);
      page = await tabs.inspect(tab.id);
    }
    const payment = page !== undefined && isPaymentShortcut(page.fields);
    const outcome = payment
      ? "choose"
      : await companion.shortcut(tab.id).catch(() => "choose" as const);
    if (outcome === "filled") return;
    // The palette lists the Entries to choose from; the popup says what's wrong.
    const status = await client.status().catch(() => "failed" as const);
    if (status === "paired" && (await openPalette(tab.id, payment ? "payment" : "entries"))) {
      return;
    }
    await browser.action.openPopup().catch(() => {});
  });
});
