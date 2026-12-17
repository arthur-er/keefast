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
    onTabActivated: [] as (() => void)[],
    onTabUpdated: [] as ((
      tabId: number,
      change: { url?: string; status?: string },
      tab?: { url?: string },
    ) => void)[],
    onInstalled: [] as (() => void)[],
    onContextMenuClicked: [] as ((
      info: { menuItemId: string | number; frameUrl?: string },
      tab?: { id?: number },
    ) => void)[],
  };

  let allSitesGranted = false;
  const registeredScripts = new Map<string, { id: string; allFrames?: boolean }>();
  const openTabs = new Map<
    number,
    {
      id: number;
      url?: string;
      page?: InspectedPage;
      /** The tab's frames' pages, by frame id. */
      frames?: Map<number, InspectedPage>;
      /** The frame the page's focus is on, and that frame's on a sign-in field. */
      focusedFrame?: number;
    }
  >();
  const sentTabMessages: { tabId: number; message: unknown; options?: unknown }[] = [];
  const executedScripts: { target: { tabId: number; allFrames?: boolean; documentIds?: string[] }; files?: string[] }[] = [];
  const filledTabs: {
    tabId: number;
    origin: string;
    credentials: Credentials;
    frameId?: number;
  }[] = [];
  const filledParts: { tabId: number; origin: string; part: string; value: string }[] = [];
  let popupOpened = 0;
  const contextMenuItems: { id: string; title?: string }[] = [];
  /** The toolbar button's badge text: by tab, and for every tab under `undefined`. */
  const badges = new Map<number | undefined, string | null>();
  const titles = new Map<number | undefined, string>();
  /** What the service worker told the extension's own pages, such as the popup. */
  const sentRuntimeMessages: unknown[] = [];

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
      sendMessage: vi.fn(async (message: unknown) => {
        sentRuntimeMessages.push(message);
      }),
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
          target: {
            tabId: number;
            allFrames?: boolean;
            documentIds?: string[];
            frameIds?: number[];
          };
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
          if (injection.target.allFrames && source.includes("activeElement")) {
            // Where the user's focus is, frame by frame.
            if (!allSitesGranted) throw new Error("Cannot access contents of the page's frames");
            return [
              { frameId: 0, result: { protocol: "https:", onFrame: tab.focusedFrame !== undefined, inField: false } },
              ...[...(tab.frames ?? new Map()).keys()].map((frameId) => ({
                frameId,
                result: { protocol: "https:", onFrame: false, inField: frameId === tab.focusedFrame },
              })),
            ];
          }
          const frameId = injection.target.frameIds?.[0];
          const page = frameId === undefined || frameId === 0 ? tab.page : tab.frames?.get(frameId);
          if (!page) throw new Error(`no frame ${frameId}`);
          if (source.includes("inspect")) {
            return [{ result: page }];
          }
          if (source.includes("fillPart(")) {
            const [origin, part, value] = (injection.args ?? []) as [string, string, string];
            filledParts.push({ tabId: injection.target.tabId, origin, part, value });
            return [{ result: true }];
          }
          if (source.includes("fill(")) {
            const [origin, credentials] = (injection.args ?? []) as [string, Credentials];
            // The page script fills only a document still at the origin asked for.
            if (origin !== page.origin) return [{ result: false }];
            filledTabs.push({
              tabId: injection.target.tabId,
              origin,
              credentials,
              ...(frameId ? { frameId } : {}),
            });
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
      onActivated: {
        addListener: (fn: () => void) => listeners.onTabActivated.push(fn),
      },
      onUpdated: {
        addListener: (fn: (typeof listeners.onTabUpdated)[number]) =>
          listeners.onTabUpdated.push(fn),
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
      setBadgeText: vi.fn(async ({ tabId, text }: { tabId?: number; text: string | null }) => {
        badges.set(tabId, text);
      }),
      setBadgeBackgroundColor: vi.fn(async () => {}),
      setTitle: vi.fn(async ({ tabId, title }: { tabId?: number; title: string }) => {
        titles.set(tabId, title);
      }),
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
    filledParts,
    registeredScripts,
    contextMenuItems,
    badges,
    titles,
    sentRuntimeMessages,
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

/** Starts the service worker, as the browser does, with keefast as `setUp` leaves it. */
async function loadBackground(setUp: (keefast: FakeKeefast) => void = () => {}) {
  vi.resetModules();
  keefast = new FakeKeefast();
  setUp(keefast);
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

describe("the popup on any tab, the palette's modes and the keyboard commands", () => {
  const alice = { uuid: "0011", name: "Shop", username: "alice@example.com", password: "s3cret" };
  const carol = {
    uuid: "0033",
    name: "Bank",
    username: "carol",
    password: "pa55",
    totp: "123456",
    group: "Money",
  };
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

  /** A new tab page: the extension can't read or fill it. */
  function openNewTab(tabId: number) {
    mock.openTabs.set(tabId, { id: tabId, url: "chrome://newtab/" });
  }

  async function ask<T>(request: object): Promise<{ ok: boolean; value: T }> {
    return mock.sendRuntimeMessage(request);
  }

  async function press(command: string, tabId: number) {
    for (const listener of mock.listeners.onCommand) {
      await listener(command, { id: tabId });
    }
  }

  function paletteUrl(tabId: number): string | undefined {
    const opened = mock.sentTabMessages.filter(
      (entry) =>
        entry.tabId === tabId && (entry.message as { type?: string }).type === "open-palette",
    );
    return (opened.at(-1)?.message as { url?: string } | undefined)?.url;
  }

  async function fromPalette<T>(tabId: number, request: object): Promise<T> {
    const url = paletteUrl(tabId)!;
    const token = new URL(url).hash.slice(1);
    const answer = await mock.sendRuntimeMessage<{ ok: true; value: T }>(
      { type: "palette", token, request },
      { id: "ext-id", tab: { id: tabId }, url },
    );
    return answer.value;
  }

  it("searches the paired Vaults from the popup on a new tab page, and has keefast copy what it found", async () => {
    await pairExtension();
    keefast.entries.set("bank.test", [carol]);
    openNewTab(1);

    expect((await ask({ type: "entries", tab: 1 })).value).toBeNull();
    const found = await ask<{ uuid: string; vault: string }[]>({
      type: "search",
      tab: 1,
      query: "bank",
    });
    expect(found.value).toEqual([expect.objectContaining({ uuid: "0033", vault: "Personal" })]);
    expect(JSON.stringify(found)).not.toContain("pa55");

    const copied = await ask({ type: "copy", tab: 1, uuid: "0033", field: "password", found: true });

    expect(copied.value).toBe(true);
    expect(keefast.copied).toEqual([{ uuid: "0033", field: "password", value: "pa55" }]);
    expect(keefast.picked).toEqual([]);
    expect(JSON.stringify([...storageState.values()])).not.toContain("pa55");
  });

  it("makes a password from the popup on a new tab page and has keefast copy it", async () => {
    await pairExtension();
    openNewTab(1);

    const made = await ask<string>({ type: "generate", tab: 1 });
    expect(made.value).toBe("G3nerated!");

    expect((await ask({ type: "copy-generated", password: "G3nerated!" })).value).toBe(true);
    expect(keefast.copiedGenerated).toEqual(["G3nerated!"]);
  });

  it("has keefast copy a field of the site's Entry from the popup's row, and another after", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    openSignIn(1);
    await ask({ type: "entries", tab: 1 });

    await ask({ type: "copy", tab: 1, uuid: "0011", field: "username" });
    await ask({ type: "copy", tab: 1, uuid: "0011", field: "password" });

    expect(keefast.copied).toEqual([
      { uuid: "0011", field: "username", value: "alice@example.com" },
      { uuid: "0011", field: "password", value: "s3cret" },
    ]);
  });

  it("asks keefast again for the site's Entries when the popup refreshes", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    openSignIn(1);
    const asked = () => keefast.received.filter(({ action }) => action === "get-logins").length;

    await ask({ type: "entries", tab: 1 });
    await ask({ type: "entries", tab: 1 });
    expect(asked()).toBe(1);

    await ask({ type: "entries", tab: 1, refresh: true });
    expect(asked()).toBe(2);
  });

  it("fills an Entry found by the popup's search into the page, as a pick", async () => {
    await pairExtension();
    keefast.entries.set("bank.test", [carol]);
    openSignIn(1);

    expect((await ask({ type: "fill-found", tab: 1, uuid: "0033" })).value).toBe(true);

    expect(keefast.picked).toEqual([
      { uuid: "0033", url: "https://shop.test/login", addUrl: true },
    ]);
    expect(mock.filledTabs.at(-1)?.credentials.username).toBe("carol");
  });

  it("lists the Entries with a Card for the popup on a payment page, without their values", async () => {
    await pairExtension();
    keefast.cards = [{ uuid: "c0de", name: "Company Visa", values: { "cc-number": "4111" } }];
    mock.openTabs.set(1, {
      id: 1,
      url: "https://shop.test/pay",
      page: page("https://shop.test/pay", { ...signIn, login: false, password: false, payment: true }),
    });

    const cards = await ask<{ uuid: string }[]>({ type: "cards", tab: 1, query: "" });

    expect(cards.value.map(({ uuid }) => uuid)).toEqual(["c0de"]);
    expect(JSON.stringify(cards)).not.toContain("4111");
  });

  it("copies the TOTP code after the popup fills a login, only once the user turned it on", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [carol]);
    openSignIn(1);

    await ask({ type: "entries", tab: 1 });
    expect((await ask({ type: "fill", tab: 1, uuid: "0033" })).value).toBe(true);
    expect(keefast.copied).toEqual([]);

    storageState.set("local:copyTotpOnFill", true);
    await ask({ type: "entries", tab: 1 });
    expect((await ask({ type: "fill", tab: 1, uuid: "0033" })).value).toBe(true);
    expect(keefast.copied).toEqual([{ uuid: "0033", field: "totp", value: "123456" }]);
  });

  it("fills one field, or has keefast copy one, from the palette's secondary actions", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice, carol]);
    openSignIn(1);
    await press("open-palette", 1);
    await fromPalette(1, { type: "open" });

    expect(await fromPalette(1, { type: "copy", uuid: "0033", found: false, field: "totp" })).toBe(
      true,
    );
    expect(keefast.copied).toEqual([{ uuid: "0033", field: "totp", value: "123456" }]);

    await press("open-palette", 1);
    await fromPalette(1, { type: "open" });
    expect(
      await fromPalette(1, { type: "fill", uuid: "0011", found: false, part: "username" }),
    ).toBe(true);
    expect(mock.filledParts).toEqual([
      { tabId: 1, origin: "https://shop.test", part: "username", value: "alice@example.com" },
    ]);
  });

  it("switches the palette between Entries, a new password and Cards", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    keefast.cards = [{ uuid: "c0de", name: "Company Visa", values: { "cc-number": "4111" } }];
    openSignIn(1);
    await press("open-palette", 1);

    expect(await fromPalette(1, { type: "open" })).toMatchObject({ mode: "entries" });
    expect(await fromPalette(1, { type: "switch", mode: "generate" })).toMatchObject({
      mode: "generate",
      entries: [],
    });
    expect(await fromPalette(1, { type: "generate" })).toBe("G3nerated!");
    expect(await fromPalette(1, { type: "copy-generated", password: "G3nerated!" })).toBe(true);
    expect(await fromPalette(1, { type: "generate", length: 12, symbols: false })).toBe(
      "G3neratedxxx",
    );
    expect(await fromPalette(1, { type: "copy-generated", password: "G3neratedxxx" })).toBe(true);
    expect(await fromPalette(1, { type: "switch", mode: "payment" })).toMatchObject({
      mode: "payment",
    });
    const back = await fromPalette<{ mode: string; entries: { uuid: string }[] }>(1, {
      type: "switch",
      mode: "entries",
    });
    expect(back.mode).toBe("entries");
    expect(back.entries.map(({ uuid }) => uuid)).toEqual(["0011"]);

    // Copying is opened from the context menu, for one field: the palette can't switch to it.
    const url = paletteUrl(1)!;
    const refused = await mock.sendRuntimeMessage<{ ok: boolean }>(
      { type: "palette", token: new URL(url).hash.slice(1), request: { type: "switch", mode: "copy" } },
      { id: "ext-id", tab: { id: 1 }, url },
    );
    expect(refused.ok).toBe(false);
  });

  it("opens the palette from its keyboard command even on a site with one Entry", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    openSignIn(1);

    await press("open-palette", 1);

    expect(paletteUrl(1)).toBeDefined();
    expect(mock.filledTabs).toEqual([]);
  });

  it("fills the TOTP code, a new password and a Card from their keyboard commands", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [carol]);
    openSignIn(1);

    await press("fill-totp", 1);
    expect(mock.filledParts).toEqual([
      { tabId: 1, origin: "https://shop.test", part: "totp", value: "123456" },
    ]);

    await press("generate-password", 1);
    expect(await fromPalette(1, { type: "open" })).toMatchObject({ mode: "generate" });

    await press("fill-card", 1);
    expect(await fromPalette(1, { type: "open" })).toMatchObject({ mode: "payment" });
  });

  it("shows the popup for a keyboard command while keefast isn't paired", async () => {
    openSignIn(1);

    await press("open-palette", 1);

    expect(mock.popupOpened).toBe(1);
    expect(paletteUrl(1)).toBeUndefined();
  });
});

describe("keefast's status, live", () => {
  const alice = { uuid: "0011", name: "Shop", username: "alice@example.com", password: "s3cret" };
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

  /** A message from the page script in `frameId` of tab 1. */
  const fromPage = <T,>(message: unknown, frameId = 0) =>
    mock.sendRuntimeMessage<T>(message, {
      id: "ext-id",
      tab: { id: 1, url: "https://shop.test/login" },
      url: "https://shop.test/login",
      frameId,
    });

  /** The toolbar button's badge text in every tab. */
  const badge = () => mock.badges.get(undefined);

  it("shows keefast's status on the toolbar button once the service worker starts", async () => {
    await vi.waitFor(() => expect(badge()).toBe("!"));
    expect(mock.titles.get(undefined)).toBe("keefast: pair this browser to fill sign-in forms");
  });

  it("shows it again after the browser restarts the service worker, without any news", async () => {
    await loadBackground((keefast) => {
      keefast.locked = true;
    });

    await vi.waitFor(() => expect(badge()).toBe("lock"));
    expect(mock.titles.get(undefined)).toBe("keefast is locked: unlock it in keefast");
  });

  it("shows keefast locking and unlocking at once, and tells the popup", async () => {
    await pairExtension();
    await vi.waitFor(() => expect(badge()).toBe(""));

    keefast.lock();
    await vi.waitFor(() => expect(badge()).toBe("lock"));
    expect(mock.sentRuntimeMessages).toContainEqual({ type: "status-changed", status: "locked" });

    keefast.unlock();
    await vi.waitFor(() => expect(badge()).toBe(""));
    expect(mock.sentRuntimeMessages.at(-1)).toEqual({ type: "status-changed", status: "paired" });
  });

  it("shows keefast isn't running once its native host goes", async () => {
    await pairExtension();

    keefast.disconnectAll();

    await vi.waitFor(() => expect(badge()).toBe("off"));
  });

  it("drops the Entries it kept the moment keefast locks: nothing fills from them after", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    openSignIn(1);
    await mock.sendRuntimeMessage({ type: "entries", tab: 1 });

    keefast.lock();
    await vi.waitFor(() => expect(badge()).toBe("lock"));
    keefast.unlock();
    await vi.waitFor(() => expect(badge()).toBe(""));

    const filled = await mock.sendRuntimeMessage<{ ok: boolean; value: boolean }>({
      type: "fill",
      tab: 1,
      uuid: "0011",
    });
    expect(filled).toEqual({ ok: true, value: false });
    expect(mock.filledTabs).toEqual([]);
  });

  it("retries a Field icon click keefast was locked for once it unlocks, in that frame only", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [alice]);
    openSignIn(1);
    keefast.lock();
    await vi.waitFor(() => expect(badge()).toBe("lock"));

    const answer = await fromPage({ type: "field-click", field: "payment" }, 3);
    expect(answer).toEqual({ kind: "unavailable", status: "locked" });
    expect(retries()).toEqual([]);

    keefast.unlock();

    await vi.waitFor(() =>
      expect(retries()).toEqual([
        { tabId: 1, message: { type: "retry-field" }, options: { frameId: 3 } },
      ]),
    );
    // Once: a later unlock retries nothing more.
    keefast.lock();
    await vi.waitFor(() => expect(badge()).toBe("lock"));
    keefast.unlock();
    await vi.waitFor(() => expect(badge()).toBe(""));
    expect(retries()).toHaveLength(1);
  });

  const retries = () =>
    mock.sentTabMessages.filter(
      ({ message }) => (message as { type?: string }).type === "retry-field",
    );

  it("tells no page when keefast unlocks unless its tooltip waited for it", async () => {
    await pairExtension();
    keefast.lock();
    await vi.waitFor(() => expect(badge()).toBe("lock"));

    keefast.unlock();

    await vi.waitFor(() => expect(badge()).toBe(""));
    expect(retries()).toEqual([]);
  });

  it("brings keefast to the front from the popup and from a tooltip, while locked", async () => {
    keefast.locked = true;

    expect(await mock.sendRuntimeMessage({ type: "open-app" })).toEqual({ ok: true, value: null });
    expect(await fromPage({ type: "open-app" }, 3)).toEqual({ ok: true, value: null });

    expect(keefast.focused).toBe(2);
  });

  it("locks keefast from the popup's Lock Vaults once paired", async () => {
    await pairExtension();

    expect(await mock.sendRuntimeMessage({ type: "lock" })).toEqual({ ok: true, value: null });

    expect(keefast.locked).toBe(true);
    await vi.waitFor(() => expect(badge()).toBe("lock"));
  });

  it("asks keefast to lock or come to the front only when asked", async () => {
    await pairExtension();
    keefast.lock();
    keefast.unlock();
    await vi.waitFor(() => expect(badge()).toBe(""));

    const actions = keefast.received.map(({ action }) => action);
    expect(actions).not.toContain("lock-database");
    expect(actions).not.toContain("keefast-focus-app");
    expect(keefast.focused).toBe(0);
  });

  it("asks again on a tab switch while keefast wasn't running", async () => {
    await loadBackground((keefast) => {
      keefast.running = false;
    });
    await vi.waitFor(() => expect(badge()).toBe("off"));
    keefast.running = true;

    vi.useFakeTimers({ toFake: ["Date"] });
    try {
      vi.setSystemTime(Date.now() + 60_000);
      mock.listeners.onTabActivated.forEach((listener) => listener());
    } finally {
      vi.useRealTimers();
    }

    await vi.waitFor(() => expect(badge()).toBe("!"));
  });
});

describe("logins submitted with the Field icons on", () => {
  const signIn: PageFields = {
    login: true,
    password: true,
    totp: false,
    newPassword: false,
    payment: false,
  };
  const pageSender = (url: string, frameId = 0, tabUrl = url) => ({
    id: "ext-id",
    tab: { id: 1, url: tabUrl },
    url,
    frameId,
  });
  /** Tells the service worker, as a page's script would, and waits for keefast to be asked. */
  const tell = (message: object, sender = pageSender("https://shop.test/login")) =>
    mock.sendRuntimeMessage(message, sender);
  const settled = () => new Promise((resolve) => setTimeout(resolve, 20));
  const actions = () => keefast.received.map(({ action }) => action);

  it("are offered to keefast to save, without asking it the site's Entries", async () => {
    await pairExtension();
    const before = actions().length;

    await tell({
      type: "submitted",
      login: { username: "alice@example.com", password: "s3cret" },
      submitUrl: "https://shop.test/session",
    });
    await settled();

    expect(keefast.saved).toEqual([
      expect.objectContaining({
        url: "https://shop.test/login",
        login: "alice@example.com",
        password: "s3cret",
      }),
    ]);
    expect(actions().slice(before)).not.toContain("get-logins");
  });

  it("are saved whole over a 2-step sign-in, its first step telling keefast nothing", async () => {
    await pairExtension();
    const before = actions().length;

    await tell({ type: "username-step", username: "alice@example.com" });
    await settled();
    expect(actions()).toHaveLength(before);

    await tell({ type: "submitted", login: { username: "", password: "s3cret" } });
    await settled();

    expect(keefast.saved).toEqual([
      expect.objectContaining({ login: "alice@example.com", password: "s3cret" }),
    ]);
  });

  it("forget a first step's username once the tab goes to another site, or closes", async () => {
    await pairExtension();
    await tell({ type: "username-step", username: "alice@example.com" });
    for (const listener of mock.listeners.onTabUpdated) {
      listener(1, { status: "loading", url: "https://elsewhere.test/" });
    }
    await tell({ type: "submitted", login: { username: "", password: "s3cret" } });

    await tell({ type: "username-step", username: "bob@example.com" });
    for (const listener of mock.listeners.onTabRemoved) listener(1);
    await tell({ type: "submitted", login: { username: "", password: "hunter2" } });
    await settled();

    expect(keefast.saved.map(({ login }) => login)).toEqual(["", ""]);
  });

  it("are offered from a login frame for the frame's own site", async () => {
    await pairExtension();

    await tell(
      { type: "submitted", login: { username: "alice", password: "s3cret" } },
      pageSender("https://login.idp.test/frame", 4, "https://shop.test/"),
    );
    await settled();

    expect(keefast.saved).toEqual([
      expect.objectContaining({ url: "https://login.idp.test/frame", login: "alice" }),
    ]);
  });

  it("start the Field icons with the user's settings, on focus only when asked", async () => {
    expect(await tell({ type: "fields-start" })).toEqual({ show: true, onlyOnFocus: false });

    storageState.set("local:fieldIconsOnFocus", true);
    expect(await tell({ type: "fields-start" })).toEqual({ show: true, onlyOnFocus: true });

    storageState.set("local:hiddenSites", ["https://shop.test"]);
    expect(await tell({ type: "fields-start" })).toMatchObject({ show: false });
  });

  it("refuses a frame's new password field icon, as frames get none", () => {
    const answered = mock.listeners.onMessage.map((listener) =>
      listener(
        { type: "field-click", field: "new-password" },
        pageSender("https://login.idp.test/frame", 4, "https://shop.test/"),
        () => {},
      ),
    );

    expect(answered).toEqual([false]);
  });

  describe("a login form in a frame", () => {
    const idp = { uuid: "0099", name: "IdP", username: "alice@idp.test", password: "idp-s3cret" };
    const shop = { uuid: "0011", name: "Shop", username: "alice@example.com", password: "s3cret" };

    function openShopWithLoginFrame() {
      mock.openTabs.set(1, {
        id: 1,
        url: "https://shop.test/",
        page: page("https://shop.test/", { ...signIn, login: false, password: false }),
        frames: new Map([[4, page("https://login.idp.test/frame", signIn)]]),
      });
    }

    it("is filled there, from its icon, with the Entries keefast gives for the frame's site", async () => {
      await pairExtension();
      keefast.entries.set("shop.test", [shop]);
      keefast.entries.set("login.idp.test", [idp]);
      openShopWithLoginFrame();

      const answer = await tell(
        { type: "field-click", field: "login" },
        pageSender("https://login.idp.test/frame", 4, "https://shop.test/"),
      );

      expect(answer).toEqual({ kind: "filled" });
      expect(mock.filledTabs).toEqual([
        {
          tabId: 1,
          frameId: 4,
          origin: "https://login.idp.test",
          credentials: { username: "alice@idp.test", password: "idp-s3cret" },
        },
      ]);
    });

    it("never gets the page's Entries, and the palette names the frame's site", async () => {
      await pairExtension();
      keefast.entries.set("shop.test", [shop]);
      openShopWithLoginFrame();

      const answer = await tell(
        { type: "field-click", field: "login" },
        pageSender("https://login.idp.test/frame", 4, "https://shop.test/"),
      );

      expect(answer).toEqual({ kind: "palette" });
      expect(mock.filledTabs).toEqual([]);
      const opened = mock.sentTabMessages.find(
        ({ message }) => (message as { type?: string }).type === "open-palette",
      )!;
      // Over the page, never in the frame.
      expect(opened.options).toEqual({ frameId: 0 });
      const url = (opened.message as { url: string }).url;
      const start = await mock.sendRuntimeMessage<{ ok: true; value: { site: string; entries: unknown[] } }>(
        { type: "palette", token: new URL(url).hash.slice(1), request: { type: "open" } },
        { id: "ext-id", tab: { id: 1 }, url },
      );
      expect(start.value).toMatchObject({ site: "login.idp.test", entries: [] });
    });

    it("is filled by the shortcut when the user is in it", async () => {
      await pairExtension();
      mock.setAllSitesGranted(true);
      keefast.entries.set("login.idp.test", [idp]);
      openShopWithLoginFrame();
      mock.openTabs.get(1)!.focusedFrame = 4;

      for (const listener of mock.listeners.onCommand) await listener("fill", { id: 1 });

      expect(mock.filledTabs).toEqual([
        expect.objectContaining({ frameId: 4, origin: "https://login.idp.test" }),
      ]);
    });

    it("is left for the page's form once the user clicks a Field icon in the page", async () => {
      await pairExtension();
      keefast.entries.set("shop.test", [shop]);
      keefast.entries.set("login.idp.test", [idp]);
      openShopWithLoginFrame();
      mock.openTabs.get(1)!.page = page("https://shop.test/", signIn);
      await tell(
        { type: "field-click", field: "login" },
        pageSender("https://login.idp.test/frame", 4, "https://shop.test/"),
      );

      await tell({ type: "field-click", field: "login" }, pageSender("https://shop.test/", 0));

      expect(mock.filledTabs.at(-1)).toEqual({
        tabId: 1,
        origin: "https://shop.test",
        credentials: { username: "alice@example.com", password: "s3cret" },
      });
    });
  });
});

describe("a tab going to another page", () => {
  it("closes its Command palette, which no longer answers, but not for an address a script changes", async () => {
    await pairExtension();
    keefast.entries.set("shop.test", [
      { uuid: "0011", name: "A", username: "a", password: "1" },
      { uuid: "0022", name: "B", username: "b", password: "2" },
    ]);
    mock.openTabs.set(1, {
      id: 1,
      url: "https://shop.test/login",
      page: page("https://shop.test/login", {
        login: true,
        password: true,
        totp: false,
        newPassword: false,
        payment: false,
      }),
    });
    for (const listener of mock.listeners.onCommand) await listener("fill", { id: 1 });
    const opened = mock.sentTabMessages.find(
      ({ message }) => (message as { type?: string }).type === "open-palette",
    )!;
    const url = (opened.message as { url: string }).url;
    const fromPalette = () =>
      mock.listeners.onMessage.map((listener) =>
        listener(
          { type: "palette", token: new URL(url).hash.slice(1), request: { type: "open" } },
          { id: "ext-id", tab: { id: 1 }, url },
          () => {},
        ),
      );
    expect(fromPalette()).toEqual([true]);

    // A single-page site changing its address keeps the palette.
    for (const listener of mock.listeners.onTabUpdated) {
      listener(1, { url: "https://shop.test/login#password" }, { url: "https://shop.test/login#password" });
    }
    expect(fromPalette()).toEqual([true]);

    for (const listener of mock.listeners.onTabUpdated) {
      listener(1, { status: "loading", url: "https://shop.test/account" });
    }

    expect(fromPalette()).toEqual([false]);
  });
});
