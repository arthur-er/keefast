import { beforeEach, describe, expect, it, vi } from "vitest";
import type { InspectedPage } from "../src/companion";
import type { Credentials, PageFields } from "../src/forms";
import type { Pairing } from "../src/keefast";
import { FakeKeefast } from "./fake-keefast";

/** Controllable browser mock for testing the service worker without Chromium. */
function createBrowserMock(keefast: FakeKeefast) {
  const listeners = {
    onMessage: [] as ((message: unknown, sender: unknown, respond: (answer: unknown) => void) => unknown)[],
    onCommand: [] as ((command: string, tab?: { id?: number }) => void | Promise<void>)[],
    onPermissionsAdded: [] as (() => void | Promise<void>)[],
    onPermissionsRemoved: [] as (() => void | Promise<void>)[],
    onTabRemoved: [] as ((tabId: number) => void)[],
    onInstalled: [] as (() => void)[],
    onContextMenuClicked: [] as ((
      info: { menuItemId: string | number; frameUrl?: string },
      tab?: { id?: number },
    ) => void)[],
  };

  let allSitesGranted = false;
  const registeredScripts = new Map<string, { id: string; allFrames?: boolean }>();
  const openTabs = new Map<number, { id: number; url?: string; page?: InspectedPage }>();
  const sentTabMessages: { tabId: number; message: unknown; options?: unknown }[] = [];
  const executedScripts: { target: { tabId: number; allFrames?: boolean; documentIds?: string[] }; files?: string[] }[] = [];
  const filledTabs: { tabId: number; origin: string; credentials: Credentials }[] = [];
  let popupOpened = 0;
  const contextMenuItems: { id: string; title?: string }[] = [];
  const badges = new Map<number, string>();

  const browser = {
    runtime: {
      id: "ext-id",
      lastError: undefined as unknown,
      getURL: (path: string) => `chrome-extension://ext-id${path}`,
      connectNative: () => {
        const port = keefast.connect();
        return {
          postMessage: (message: object) => port.postMessage(message),
          onMessage: { addListener: (fn: (message: object) => void) => port.onMessage(fn) },
          onDisconnect: { addListener: (fn: () => void) => port.onDisconnect(fn) },
          disconnect: () => port.disconnect(),
        };
      },
      onMessage: {
        addListener: (fn: (typeof listeners.onMessage)[number]) => listeners.onMessage.push(fn),
      },
      onInstalled: {
        addListener: (fn: () => void) => listeners.onInstalled.push(fn),
      },
      onStartup: { addListener: () => {} },
    },
    storage: {
      local: {
        setAccessLevel: vi.fn(async () => {}),
      },
    },
    permissions: {
      contains: vi.fn(async () => allSitesGranted),
      onAdded: {
        addListener: (fn: () => void | Promise<void>) => listeners.onPermissionsAdded.push(fn),
      },
      onRemoved: {
        addListener: (fn: () => void | Promise<void>) => listeners.onPermissionsRemoved.push(fn),
      },
    },
    scripting: {
      getRegisteredContentScripts: vi.fn(async () => [...registeredScripts.values()]),
      registerContentScripts: vi.fn(async (scripts: { id: string; allFrames?: boolean }[]) => {
        for (const script of scripts) registeredScripts.set(script.id, script);
      }),
      updateContentScripts: vi.fn(async (scripts: { id: string; allFrames?: boolean }[]) => {
        for (const script of scripts) registeredScripts.set(script.id, script);
      }),
      unregisterContentScripts: vi.fn(async ({ ids }: { ids: string[] }) => {
        for (const id of ids) registeredScripts.delete(id);
      }),
      executeScript: vi.fn(
        async (injection: {
          target: { tabId: number; allFrames?: boolean; documentIds?: string[] };
          files?: string[];
          func?: (...args: unknown[]) => unknown;
          args?: unknown[];
        }) => {
          if (injection.files) {
            executedScripts.push({ target: injection.target, files: injection.files });
            return [{ result: undefined }];
          }
          const tab = openTabs.get(injection.target.tabId);
          if (!tab?.page) return [{ result: undefined }];
          const source = injection.func?.toString() ?? "";
          if (source.includes("inspect")) {
            return [{ result: tab.page }];
          }
          if (source.includes("fill(")) {
            const [origin, credentials] = (injection.args ?? []) as [string, Credentials];
            filledTabs.push({ tabId: injection.target.tabId, origin, credentials });
            return [{ result: true }];
          }
          return [{ result: false }];
        },
      ),
    },
    tabs: {
      get: vi.fn(async (tabId: number) => {
        const tab = openTabs.get(tabId);
        if (!tab) throw new Error(`no tab ${tabId}`);
        return { id: tab.id, url: tab.url };
      }),
      query: vi.fn(async () =>
        [...openTabs.values()].map((tab) => ({
          id: tab.id,
          // Without `<all_urls>`, Chromium omits tab URLs from tabs.query({}).
          url: allSitesGranted ? tab.url : undefined,
        })),
      ),
      sendMessage: vi.fn(async (tabId: number, message: unknown, options?: unknown) => {
        sentTabMessages.push({ tabId, message, options });
      }),
      onRemoved: {
        addListener: (fn: (tabId: number) => void) => listeners.onTabRemoved.push(fn),
      },
    },
    commands: {
      onCommand: {
        addListener: (fn: (typeof listeners.onCommand)[number]) => listeners.onCommand.push(fn),
      },
    },
    action: {
      openPopup: vi.fn(async () => {
        popupOpened += 1;
      }),
      setBadgeText: vi.fn(async ({ tabId, text }: { tabId: number; text: string }) => {
        badges.set(tabId, text);
      }),
      setBadgeBackgroundColor: vi.fn(async () => {}),
    },
    contextMenus: {
      removeAll: vi.fn(async () => {
        contextMenuItems.length = 0;
      }),
      create: vi.fn((item: { id: string; title?: string }, done?: () => void) => {
        contextMenuItems.push(item);
        done?.();
      }),
      onClicked: {
        addListener: (fn: (typeof listeners.onContextMenuClicked)[number]) =>
          listeners.onContextMenuClicked.push(fn),
      },
    },
  };

  async function sendRuntimeMessage<T = unknown>(
    message: unknown,
    sender: Record<string, unknown> = { id: "ext-id" },
  ): Promise<T> {
    return new Promise((resolve) => {
      for (const listener of listeners.onMessage) {
        listener(message, sender, (answer) => resolve(answer as T));
      }
    });
  }

  return {
    browser,
    listeners,
    openTabs,
    sentTabMessages,
    executedScripts,
    filledTabs,
    registeredScripts,
    contextMenuItems,
    badges,
    sendRuntimeMessage,
    get popupOpened() {
      return popupOpened;
    },
    setAllSitesGranted(granted: boolean) {
      allSitesGranted = granted;
    },
  };
}

let keefast: FakeKeefast;
let mock: ReturnType<typeof createBrowserMock>;
let storageState: Map<string, unknown>;

async function loadBackground() {
  vi.resetModules();
  keefast = new FakeKeefast();
  mock = createBrowserMock(keefast);
  storageState = new Map<string, unknown>();

  vi.doMock("wxt/browser", () => ({ browser: mock.browser }));
  vi.doMock("wxt/utils/define-background", () => ({
    defineBackground: (main: () => void) => main,
  }));
  vi.doMock("wxt/utils/storage", () => ({
    storage: {
      defineItem: <T,>(key: string, { fallback }: { fallback: T }) => ({
        getValue: async (): Promise<T> =>
          storageState.has(key) ? (storageState.get(key) as T) : fallback,
        setValue: async (value: T): Promise<void> => {
          storageState.set(key, value);
        },
      }),
    },
  }));

  const { default: startBackground } = await import("../src/entrypoints/background");
  (startBackground as unknown as () => void)();
}

/** Pairs the mocked service worker with `keefast` and stores its Pairing. */
async function pairExtension() {
  const answer = await mock.sendRuntimeMessage<{ ok: boolean }>({ type: "pair" });
  expect(answer.ok).toBe(true);
  expect((storageState.get("local:pairings") as Pairing[]).length).toBeGreaterThan(0);
}

const page = (url: string, fields: PageFields): InspectedPage => ({
  url,
  origin: new URL(url).origin,
  fields,
});

beforeEach(async () => {
  await loadBackground();
});

describe("Alt+Shift+K shortcut", () => {
  const alice = { uuid: "0011", name: "Shop", username: "alice@example.com", password: "s3cret" };
  const twoFa = {
    uuid: "0022",
    name: "Shop (2FA)",
    username: "alice@example.com",
    password: "s3cret",
    totp: "123456",
  };

  async function pressShortcut(tabId: number) {
    for (const listener of mock.listeners.onCommand) {
      await listener("fill", { id: tabId });
    }
  }

  /** Asks the open Command palette what mode it opened in. */
  async function openedPaletteMode(tabId: number): Promise<string | undefined> {
    const openMsg = mock.sentTabMessages.find(
      (entry) =>
        entry.tabId === tabId &&
        typeof entry.message === "object" &&
        entry.message !== null &&
        (entry.message as { type?: string }).type === "open-palette",
    );
    if (!openMsg) return undefined;
    const url = (openMsg.message as { url: string }).url;
    const token = new URL(url).hash.slice(1);
    const answer = await mock.sendRuntimeMessage<{ ok: true; value: { mode: string } }>(
      { type: "palette", token, request: { type: "open" } },
      { id: "ext-id", tab: { id: tabId }, url },
    );
    return answer.value.mode;
  }

  it("opens the Card Command palette on a guest checkout with an email field", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    mock.openTabs.set(1, {
      id: 1,
      url: "https://shop.test/checkout",
      page: page("https://shop.test/checkout", {
        login: true,
        password: false,
        totp: false,
        newPassword: false,
        payment: true,
      }),
    });

    await pressShortcut(1);

    expect(mock.filledTabs).toEqual([]);
    expect(await openedPaletteMode(1)).toBe("payment");
  });

  it("still fills a real sign-in form with a password field even if payment fields exist", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    mock.openTabs.set(1, {
      id: 1,
      url: "https://shop.test/checkout",
      page: page("https://shop.test/checkout", {
        login: true,
        password: true,
        totp: false,
        newPassword: false,
        payment: true,
      }),
    });

    await pressShortcut(1);

    expect(mock.filledTabs).toEqual([
      { tabId: 1, origin: "https://shop.test", credentials: { username: "alice@example.com", password: "s3cret" } },
    ]);
    expect(await openedPaletteMode(1)).toBeUndefined();
  });

  it("still fills a username-only sign-in step when there are no payment fields", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    mock.openTabs.set(1, {
      id: 1,
      url: "https://shop.test/login",
      page: page("https://shop.test/login", {
        login: true,
        password: false,
        totp: false,
        newPassword: false,
        payment: false,
      }),
    });

    await pressShortcut(1);

    expect(mock.filledTabs).toEqual([
      { tabId: 1, origin: "https://shop.test", credentials: { username: "alice@example.com", password: "s3cret" } },
    ]);
  });

  it("still fills a 2FA step", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [twoFa]);
    mock.openTabs.set(1, {
      id: 1,
      url: "https://shop.test/2fa",
      page: page("https://shop.test/2fa", {
        login: false,
        password: false,
        totp: true,
        newPassword: false,
        payment: false,
      }),
    });

    await pressShortcut(1);

    expect(mock.filledTabs).toEqual([
      {
        tabId: 1,
        origin: "https://shop.test",
        credentials: { username: "alice@example.com", password: "s3cret", totp: "123456" },
      },
    ]);
  });
});

describe("Field icons permission and frame injection", () => {
  it("injects Field icons into all frames when showing on a site again", async () => {
    mock.setAllSitesGranted(true);
    mock.openTabs.set(7, { id: 7, url: "https://shop.test/checkout" });
    storageState.set("local:hiddenSites", ["https://shop.test"]);

    const answer = await mock.sendRuntimeMessage<{ ok: boolean }>({ type: "show-on-site", tab: 7 });

    expect(answer.ok).toBe(true);
    expect(storageState.get("local:hiddenSites")).toEqual([]);
    expect(mock.executedScripts).toContainEqual({
      target: { tabId: 7, allFrames: true },
      files: ["/fields.js"],
    });
  });

  it("injects Field icons across open tabs and frames from permissions.onAdded even if the popup closed", async () => {
    mock.setAllSitesGranted(true);
    mock.openTabs.set(1, { id: 1, url: "https://shop.test/checkout" });
    mock.openTabs.set(2, { id: 2, url: "http://intranet.local/login" });
    mock.openTabs.set(3, { id: 3, url: "chrome://extensions" });

    for (const listener of mock.listeners.onPermissionsAdded) {
      await listener();
    }

    await vi.waitFor(() => {
      expect(mock.registeredScripts.get("fields")).toMatchObject({ id: "fields", allFrames: true });
      expect(mock.executedScripts).toContainEqual({
        target: { tabId: 1, allFrames: true },
        files: ["/fields.js"],
      });
      expect(mock.executedScripts).toContainEqual({
        target: { tabId: 2, allFrames: true },
        files: ["/fields.js"],
      });
    });
    expect(mock.executedScripts.some((entry) => entry.target.tabId === 3)).toBe(false);
  });

  it("sends hide-fields to all open tabs and frames when Field icons permission is revoked", async () => {
    mock.setAllSitesGranted(true);
    mock.openTabs.set(1, { id: 1, url: "https://shop.test/checkout" });
    mock.openTabs.set(2, { id: 2, url: "https://example.com/login" });
    for (const listener of mock.listeners.onPermissionsAdded) {
      await listener();
    }
    await vi.waitFor(() => expect(mock.registeredScripts.has("fields")).toBe(true));

    // Revoking `<all_urls>` removes `url` from `tabs.query({})` results as Chromium does.
    mock.setAllSitesGranted(false);
    for (const listener of mock.listeners.onPermissionsRemoved) {
      await listener();
    }

    await vi.waitFor(() => {
      expect(mock.registeredScripts.has("fields")).toBe(false);
      expect(mock.sentTabMessages).toContainEqual({
        tabId: 1,
        message: { type: "hide-fields" },
        options: {},
      });
      expect(mock.sentTabMessages).toContainEqual({
        tabId: 2,
        message: { type: "hide-fields" },
        options: {},
      });
    });
  });
});

describe("Main Entry, Shift+click and the context menu", () => {
  const alice = { uuid: "0011", name: "Shop", username: "alice@example.com", password: "s3cret" };
  const bob = { uuid: "0022", name: "Shop (Bob)", username: "bob@example.com", password: "hunter2" };
  const signIn: PageFields = {
    login: true,
    password: true,
    totp: false,
    newPassword: false,
    payment: false,
  };

  function openSignIn(tabId: number) {
    mock.openTabs.set(tabId, {
      id: tabId,
      url: "https://shop.test/login",
      page: page("https://shop.test/login", signIn),
    });
  }

  async function pressShortcut(tabId: number) {
    for (const listener of mock.listeners.onCommand) {
      await listener("fill", { id: tabId });
    }
  }

  async function clickMenu(tabId: number, menuItemId: string) {
    for (const listener of mock.listeners.onContextMenuClicked) {
      listener({ menuItemId }, { id: tabId });
    }
  }

  /** The URL of the Command palette keefast opened in the tab, if it did. */
  function paletteUrl(tabId: number): string | undefined {
    const opened = mock.sentTabMessages.filter(
      (entry) =>
        entry.tabId === tabId && (entry.message as { type?: string }).type === "open-palette",
    );
    return (opened.at(-1)?.message as { url?: string } | undefined)?.url;
  }

  /** Sends `request` from the Command palette open in the tab, as its page would. */
  async function fromPalette<T>(tabId: number, request: object): Promise<T> {
    const url = paletteUrl(tabId)!;
    const token = new URL(url).hash.slice(1);
    const answer = await mock.sendRuntimeMessage<{ ok: true; value: T }>(
      { type: "palette", token, request },
      { id: "ext-id", tab: { id: tabId }, url },
    );
    return answer.value;
  }

  const filledWith = (credentials: Credentials) => [
    { tabId: 1, origin: "https://shop.test", credentials },
  ];

  it("fills a site's Main Entry from the shortcut among several Entries", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice, bob]);
    storageState.set("local:siteDefaults", { "https://shop.test": "0022" });
    openSignIn(1);

    await pressShortcut(1);

    expect(mock.filledTabs).toEqual(
      filledWith({ username: "bob@example.com", password: "hunter2" }),
    );
    expect(paletteUrl(1)).toBeUndefined();
  });

  it("opens the Command palette when the Main Entry is no longer among the site's Entries", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice, bob]);
    storageState.set("local:siteDefaults", { "https://shop.test": "0099" });
    openSignIn(1);

    await pressShortcut(1);

    expect(mock.filledTabs).toEqual([]);
    expect(paletteUrl(1)).toBeDefined();
  });

  it("opens the Command palette on Shift+click even when the site has one Entry", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    openSignIn(1);
    const sender = {
      id: "ext-id",
      tab: { id: 1, url: "https://shop.test/login" },
      url: "https://shop.test/login",
      frameId: 0,
    };

    const chosen = await mock.sendRuntimeMessage(
      { type: "field-click", field: "login", choose: true },
      sender,
    );

    expect(chosen).toEqual({ kind: "palette" });
    expect(mock.filledTabs).toEqual([]);
    expect(await fromPalette<{ mode: string }>(1, { type: "open" })).toMatchObject({
      mode: "entries",
    });
  });

  it("fills the site's only Entry on a plain click", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    openSignIn(1);

    const answer = await mock.sendRuntimeMessage(
      { type: "field-click", field: "login" },
      {
        id: "ext-id",
        tab: { id: 1, url: "https://shop.test/login" },
        url: "https://shop.test/login",
        frameId: 0,
      },
    );

    expect(answer).toEqual({ kind: "filled" });
    expect(mock.filledTabs).toEqual(
      filledWith({ username: "alice@example.com", password: "s3cret" }),
    );
  });

  it("remembers the first Entry picked in the Command palette as the Main Entry and lists it first", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice, bob]);
    openSignIn(1);
    await pressShortcut(1);
    await fromPalette(1, { type: "open" });

    expect(await fromPalette(1, { type: "fill", uuid: "0022" })).toBe(true);
    expect(storageState.get("local:siteDefaults")).toEqual({ "https://shop.test": "0022" });

    await pressShortcut(1);
    expect(mock.filledTabs.at(-1)?.credentials.username).toBe("bob@example.com");
  });

  it("pins and unpins the Main Entry from the Command palette", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice, bob]);
    storageState.set("local:autoSetMainOnPick", false);
    openSignIn(1);
    await pressShortcut(1);

    await fromPalette(1, { type: "set-main", uuid: "0022" });
    const listed = await fromPalette<{ entries: { uuid: string }[]; mainEntry?: string }>(1, {
      type: "open",
    });
    expect(listed.mainEntry).toBe("0022");
    expect(listed.entries.map((entry) => entry.uuid)).toEqual(["0022", "0011"]);

    await fromPalette(1, { type: "set-main", uuid: null });
    expect(storageState.get("local:siteDefaults")).toEqual({});
  });

  it("pins the Main Entry from the popup", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice, bob]);
    openSignIn(1);

    await mock.sendRuntimeMessage({ type: "set-main", tab: 1, uuid: "0011" });

    expect(storageState.get("local:siteDefaults")).toEqual({ "https://shop.test": "0011" });
  });

  it("adds its context menu items when installed", async () => {
    for (const listener of mock.listeners.onInstalled) listener();

    await vi.waitFor(() =>
      expect(mock.contextMenuItems.map((item) => item.id)).toEqual(
        expect.arrayContaining([
          "keefast-choose",
          "keefast-fill",
          "keefast-fill-card",
          "keefast-copy-password",
        ]),
      ),
    );
  });

  it("copies the site's only Entry's password through keefast from the context menu, never through the page or storage", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    openSignIn(1);

    await clickMenu(1, "keefast-copy-password");

    await vi.waitFor(() => expect(mock.badges.get(1)).toBe("✓"));
    expect(keefast.copied).toEqual([{ uuid: "0011", field: "password", value: "s3cret" }]);
    expect(mock.filledTabs).toEqual([]);
    expect(JSON.stringify(mock.sentTabMessages)).not.toContain("s3cret");
    expect(JSON.stringify([...storageState.values()])).not.toContain("s3cret");
  });

  it("opens the copy Command palette on a site with several Entries and no Main Entry", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice, bob]);
    openSignIn(1);

    await clickMenu(1, "keefast-copy-username");

    await vi.waitFor(() => expect(paletteUrl(1)).toBeDefined());
    expect(await fromPalette(1, { type: "open" })).toMatchObject({
      mode: "copy",
      copyField: "username",
    });
    expect(await fromPalette(1, { type: "copy", uuid: "0022" })).toBe(true);
    expect(keefast.copied).toEqual([{ uuid: "0022", field: "username", value: "bob@example.com" }]);
  });
});
