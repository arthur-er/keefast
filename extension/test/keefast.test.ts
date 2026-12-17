import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  KeefastClient,
  KeefastError,
  type KeefastEvent,
  type NativePort,
  type Pairing,
} from "../src/keefast";
import { FakeKeefast } from "./fake-keefast";

class MemoryStore {
  pairings: Pairing[] = [];
  async load() {
    return this.pairings;
  }
  async save(pairings: Pairing[]) {
    this.pairings = pairings;
  }
}

let keefast: FakeKeefast;
let store: MemoryStore;
let client: KeefastClient;

beforeEach(() => {
  keefast = new FakeKeefast();
  store = new MemoryStore();
  client = new KeefastClient(keefast.connect, store);
});

const alice = { uuid: "0011", name: "Example", username: "alice", password: "s3cret" };

describe("status", () => {
  it("is not running when the native host can't reach keefast", async () => {
    keefast.running = false;

    expect(await client.status()).toBe("not-running");
  });

  it("is not running when the native host isn't installed", async () => {
    const missing = new KeefastClient(() => disconnectedPort(), store);

    expect(await missing.status()).toBe("not-running");
  });

  it("is locked when keefast has no Vault open", async () => {
    keefast.locked = true;

    expect(await client.status()).toBe("locked");
  });

  it("is unpaired before the user has paired the extension", async () => {
    expect(await client.status()).toBe("unpaired");
  });

  it("is unpaired when the stored Pairing is unknown to the open Vault", async () => {
    store.pairings = [{ id: "Old browser", key: "a2V5" }];

    expect(await client.status()).toBe("unpaired");
  });
});

describe("pairingStatus", () => {
  const bob = { uuid: "0022", name: "Work", username: "bob", password: "w0rk" };

  /** Opens a second Vault in keefast, with an Entry for example.com, and shows it. */
  function showWorkVault() {
    keefast.otherVaults = [
      { hash: "work-hash", pairings: new Map(), entries: new Map([["example.com", [bob]]]) },
    ];
    keefast.shownVault = 1;
  }

  it("offers to pair the Vault keefast shows when only another Vault is paired", async () => {
    keefast.entries.set("example.com", [alice]);
    await client.pair();
    showWorkVault();

    expect(await client.status()).toBe("paired");
    expect(await client.pairingStatus()).toEqual({ status: "paired", unpairedVault: true });
    // The extension gets nothing from the Vault it isn't paired with (ADR 0005).
    expect((await client.entries("https://example.com/")).map(({ uuid }) => uuid)).toEqual([
      "0011",
    ]);
  });

  it("doesn't offer to pair again once the Vault keefast shows is paired", async () => {
    await client.pair();
    expect(await client.pairingStatus()).toEqual({ status: "paired", unpairedVault: false });

    showWorkVault();
    await client.pair();
    expect(await client.pairingStatus()).toEqual({ status: "paired", unpairedVault: false });

    keefast.shownVault = 0;
    expect(await client.pairingStatus()).toEqual({ status: "paired", unpairedVault: false });
  });

  it("is unpaired, with a Vault to pair, before the user has paired the extension", async () => {
    expect(await client.pairingStatus()).toEqual({ status: "unpaired", unpairedVault: true });
  });

  it("is locked when keefast has no Vault open", async () => {
    keefast.locked = true;

    expect(await client.pairingStatus()).toEqual({ status: "locked", unpairedVault: false });
  });
});

describe("pair", () => {
  it("pairs with the open Vault under the name the user gives, and remembers it", async () => {
    await client.pair();

    expect(store.pairings).toEqual([{ id: "Chromium", key: keefast.pairings.get("Chromium") }]);
    expect(await client.status()).toBe("paired");
  });

  it("proves it holds the session key, and sends a new identification key", async () => {
    await client.pair();

    const keyExchange = keefast.received.find((m) => m.action === "change-public-keys")!;
    const associate = keefast.received.find((m) => m.action === "associate")!;
    expect(associate.key).toBe(keyExchange.publicKey);
    expect(associate.idKey).not.toBe(keyExchange.publicKey);
  });

  it("fails when the user turns the Pairing down", async () => {
    keefast.pairingName = undefined;

    await expect(client.pair()).rejects.toMatchObject({ reason: "denied" });
    expect(store.pairings).toEqual([]);
  });

  it("keeps another Vault's Pairing of the same name", async () => {
    keefast.entries.set("example.com", [alice]);
    await client.pair();
    const bob = { uuid: "0022", name: "Work", username: "bob", password: "w0rk" };
    keefast.otherVaults = [
      { hash: "work-hash", pairings: new Map(), entries: new Map([["example.com", [bob]]]) },
    ];
    keefast.shownVault = 1;

    await client.pair();

    expect(store.pairings.map(({ id }) => id)).toEqual(["Chromium", "Chromium"]);
    expect((await client.entries("https://example.com/")).map(({ uuid }) => uuid)).toEqual([
      "0011",
      "0022",
    ]);
  });

  it("keeps Pairings with other Vaults", async () => {
    store.pairings = [{ id: "Work", key: "d29yaw==" }];

    await client.pair();

    expect(store.pairings.map((pairing) => pairing.id)).toEqual(["Work", "Chromium"]);
  });
});

describe("entries", () => {
  beforeEach(async () => {
    keefast.entries.set("example.com", [alice]);
    await client.pair();
  });

  it("gets the Entries for the site from the paired Vaults", async () => {
    const logins = await client.entries("https://example.com/login", "https://example.com/session");

    expect(logins).toEqual([{ ...alice, hasTotp: false, group: "Passwords" }]);
    const request = keefast.received.find((m) => m.action === "get-logins")!;
    expect(request.url).toBe("https://example.com/login");
    expect(request.submitUrl).toBe("https://example.com/session");
    expect(request.keys).toEqual([{ id: "Chromium", key: keefast.pairings.get("Chromium") }]);
  });

  it("has none for a site without Entries", async () => {
    expect(await client.entries("https://elsewhere.org/")).toEqual([]);
  });

  it("waits for the user's Access decision", async () => {
    keefast.holdLogins = true;
    let answered = false;
    const logins = client.entries("https://example.com/").then((found) => {
      answered = true;
      return found;
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(answered).toBe(false);

    keefast.release();

    expect(await logins).toEqual([{ ...alice, hasTotp: false, group: "Passwords" }]);
  });

  it("fails as locked when keefast was locked meanwhile", async () => {
    keefast.locked = true;

    await expect(client.entries("https://example.com/")).rejects.toMatchObject({
      reason: "locked",
    });
  });

  it("rejects a reply that doesn't answer its request's nonce", async () => {
    keefast.wrongNonce = true;

    await expect(client.entries("https://example.com/")).rejects.toBeInstanceOf(KeefastError);
  });

  it("rejects a reply it can't read", async () => {
    keefast.garbled = true;

    await expect(client.entries("https://example.com/")).rejects.toBeInstanceOf(KeefastError);
  });
});

describe("saveLogin", () => {
  const login = {
    url: "https://example.com/login",
    submitUrl: "https://example.com/session",
    username: "alice",
    password: "n3w-s3cret",
  };

  beforeEach(async () => {
    await client.pair();
  });

  it("sends the login for the user to save in keefast", async () => {
    expect(await client.saveLogin({ ...login, uuid: "0011" })).toBe(true);

    expect(keefast.saved).toEqual([
      expect.objectContaining({
        id: "Chromium",
        url: "https://example.com/login",
        submitUrl: "https://example.com/session",
        login: "alice",
        password: "n3w-s3cret",
        uuid: "0011",
      }),
    ]);
  });

  it("proves its Pairing first, as keefast requires", async () => {
    await client.saveLogin(login);

    const actions = keefast.received.map((m) => m.action);
    expect(actions.lastIndexOf("test-associate")).toBeLessThan(actions.indexOf("set-login"));
  });

  it("says so when the user turns the login down", async () => {
    keefast.savesLogins = false;

    expect(await client.saveLogin(login)).toBe(false);
    expect(keefast.saved).toEqual([]);
  });

  it("sends nothing while unpaired", async () => {
    store.pairings = [];

    await expect(client.saveLogin(login)).rejects.toBeInstanceOf(KeefastError);
    expect(keefast.received.map((m) => m.action)).not.toContain("set-login");
  });

  it("fails as locked when keefast is locked", async () => {
    keefast.locked = true;

    await expect(client.saveLogin(login)).rejects.toMatchObject({ reason: "locked" });
  });
});

describe("totp", () => {
  const github = { uuid: "0044", name: "GitHub", username: "alice", password: "s3cret" };

  beforeEach(async () => {
    await client.pair();
  });

  it("says which Entries keefast gave have TOTP", async () => {
    keefast.entries.set("example.com", [alice, { ...github, totp: "123456" }]);

    const entries = await client.entries("https://example.com/");

    expect(entries.map(({ hasTotp }) => hasTotp)).toEqual([false, true]);
  });

  it("gets the current code of an Entry keefast gave for a site", async () => {
    keefast.entries.set("example.com", [{ ...github, totp: "123456" }]);
    await client.entries("https://example.com/");
    keefast.entries.set("example.com", [{ ...github, totp: "654321" }]);
    await client.entries("https://example.com/");

    expect(await client.totp("0044")).toBe("654321");
    expect(keefast.received.at(-1)).toMatchObject({ action: "get-totp", uuid: "0044" });
  });

  it("has none for an Entry keefast didn't give", async () => {
    keefast.entries.set("example.com", [{ ...github, totp: "123456" }]);

    expect(await client.totp("0044")).toBeUndefined();
  });

  it("fails as locked when keefast is locked", async () => {
    keefast.locked = true;

    await expect(client.totp("0044")).rejects.toMatchObject({ reason: "locked" });
  });
});

describe("generatePassword", () => {
  it("gets a password made with the user's generator settings", async () => {
    expect(await client.generatePassword()).toBe("G3nerated!");
  });

  it("fails as denied when the settings can't make a password", async () => {
    keefast.generated = undefined;

    await expect(client.generatePassword()).rejects.toMatchObject({ reason: "denied" });
  });

  it("fails as not running without keefast", async () => {
    keefast.running = false;

    await expect(client.generatePassword()).rejects.toMatchObject({ reason: "not-running" });
  });
});

describe("search", () => {
  beforeEach(async () => {
    keefast.entries.set("other.test", [{ ...alice, group: "Work / Email", totp: "123456" }]);
    await client.pair();
  });

  it("finds Entries in the paired Vaults whatever their site, without passwords", async () => {
    const found = await client.search("https://example.com/login", undefined, "alice");

    expect(found).toEqual([
      {
        uuid: "0011",
        name: "Example",
        username: "alice",
        url: "",
        group: "Work / Email",
        vault: "Personal",
        hasTotp: true,
      },
    ]);
    const request = keefast.received.find((m) => m.action === "keefast-search-entries")!;
    expect(request.url).toBe("https://example.com/login");
    expect(request.submitUrl).toBe("https://example.com/login");
    expect(request.query).toBe("alice");
    expect(request.keys).toEqual([{ id: "Chromium", key: keefast.pairings.get("Chromium") }]);
  });

  it("fails as locked when keefast is locked", async () => {
    keefast.locked = true;

    await expect(client.search("https://example.com/", undefined, "a")).rejects.toMatchObject({
      reason: "locked",
    });
  });
});

describe("pick", () => {
  beforeEach(async () => {
    keefast.entries.set("other.test", [{ ...alice, totp: "123456" }]);
    await client.pair();
  });

  it("gets the picked Entry with its password and current TOTP code", async () => {
    const entry = await client.pick("0011", "https://example.com/login", undefined, false);

    expect(entry).toEqual({ ...alice, hasTotp: true, group: "Passwords", totp: "123456" });
  });

  it("asks keefast to add the site to the Entry when told to", async () => {
    await client.pick("0011", "https://example.com/login", undefined, true);

    expect(keefast.picked).toEqual([
      { uuid: "0011", url: "https://example.com/login", addUrl: true },
    ]);
  });

  it("has none for an Entry keefast doesn't give", async () => {
    expect(await client.pick("9999", "https://example.com/", undefined, false)).toBeUndefined();
  });
});

describe("connection", () => {
  it("exchanges keys once per connection", async () => {
    await client.status();
    await client.status();

    expect(keefast.connections).toBe(1);
    expect(keefast.received.filter((m) => m.action === "change-public-keys")).toHaveLength(1);
  });

  it("reconnects, with new keys, once keefast is back", async () => {
    keefast.running = false;
    expect(await client.status()).toBe("not-running");

    keefast.running = true;

    expect(await client.status()).toBe("unpaired");
    expect(keefast.connections).toBe(2);
  });
});

function disconnectedPort(): NativePort {
  const listeners: (() => void)[] = [];
  queueMicrotask(() => listeners.forEach((listener) => listener()));
  return {
    postMessage: () => {},
    onMessage: () => {},
    onDisconnect: (listener) => listeners.push(listener),
    disconnect: () => {},
  };
}

describe("searchForm and fillForm", () => {
  const visa = {
    uuid: "c0de",
    name: "Company Visa",
    values: { "cc-number": "4111 1111 1111 1111", "cc-csc": "737", "cc-unknown": "x" },
  };

  beforeEach(async () => {
    keefast.cards = [visa];
    await client.pair();
  });

  it("lists the Entries with a Card, without their values", async () => {
    const found = await client.searchForm("payment", "https://shop.test/pay", undefined, "");

    expect(found).toEqual([
      {
        uuid: "c0de",
        name: "Company Visa",
        username: "",
        url: "",
        group: "",
        vault: "",
        hasTotp: false,
      },
    ]);
    const request = keefast.received.find((m) => m.action === "keefast-search-entries")!;
    expect(request).toMatchObject({ form: "payment", query: "", url: "https://shop.test/pay" });
  });

  it("gets the picked Card's values by token, for the page and its frame", async () => {
    const card = await client.fillForm(
      "payment",
      "c0de",
      "https://shop.test/pay",
      undefined,
      "https://js.payments.test/frame",
    );

    expect(card).toEqual({
      uuid: "c0de",
      name: "Company Visa",
      // Only tokens the extension knows.
      values: { "cc-number": "4111 1111 1111 1111", "cc-csc": "737" },
    });
    expect(keefast.filledForms).toEqual([
      { uuid: "c0de", url: "https://shop.test/pay", frameUrl: "https://js.payments.test/frame" },
    ]);
  });

  it("gets nothing for a Card keefast won't give", async () => {
    keefast.cards = [{ ...visa, denied: ["shop.test"] }];

    const url = "https://shop.test/pay";
    expect(await client.fillForm("payment", "c0de", url, undefined, url)).toBeUndefined();
  });
});

describe("copyField", () => {
  const carol = {
    uuid: "0033",
    name: "Example (2FA)",
    username: "carol",
    password: "pa55",
    totp: "123456",
  };
  const url = "https://example.com/login";

  beforeEach(async () => {
    keefast.entries.set("example.com", [carol]);
    await client.pair();
  });

  it("has keefast copy a field of the site's Entry, naming the site and the Pairings", async () => {
    expect(await client.copyField("0033", "username", url)).toBe(true);
    expect(await client.copyField("0033", "password", url)).toBe(true);
    expect(await client.copyField("0033", "totp", url)).toBe(true);

    expect(keefast.copied).toEqual([
      { uuid: "0033", field: "username", value: "carol" },
      { uuid: "0033", field: "password", value: "pa55" },
      { uuid: "0033", field: "totp", value: "123456" },
    ]);
    const [sent] = keefast.received.filter(({ action }) => action === "keefast-copy-field");
    expect(sent).toMatchObject({ uuid: "0033", field: "username", url, submitUrl: url });
    expect(sent!.keys).toHaveLength(1);
  });

  it("copies nothing from an Entry keefast won't give the site", async () => {
    expect(await client.copyField("0033", "password", "https://other.test/login")).toBe(false);
    expect(keefast.copied).toEqual([]);
  });

  it("copies an Entry picked for the site in the palette, and gets its TOTP code after", async () => {
    await client.pick("0033", "https://other.test/login", undefined, false);

    expect(await client.totp("0033")).toBe("123456");
    expect(await client.copyField("0033", "password", "https://other.test/login")).toBe(true);
    expect(keefast.copied).toEqual([{ uuid: "0033", field: "password", value: "pa55" }]);
  });
});

describe("searchWithoutSite and copyFieldWithoutSite", () => {
  beforeEach(async () => {
    keefast.entries.set("other.test", [{ ...alice, totp: "123456" }]);
    await client.pair();
  });

  it("searches the paired Vaults naming no site, without passwords", async () => {
    const found = await client.searchWithoutSite("alice");

    expect(found).toEqual([
      {
        uuid: "0011",
        name: "Example",
        username: "alice",
        url: "",
        group: "",
        vault: "Personal",
        hasTotp: true,
      },
    ]);
    const request = keefast.received.find((m) => m.action === "keefast-search-entries")!;
    expect(request).not.toHaveProperty("url");
    expect(request).not.toHaveProperty("submitUrl");
    expect(JSON.stringify(found)).not.toContain("s3cret");
  });

  it("has keefast copy a found Entry's field naming no site, and gets no value back", async () => {
    expect(await client.copyFieldWithoutSite("0011", "password")).toBe(true);

    expect(keefast.copied).toEqual([{ uuid: "0011", field: "password", value: "s3cret" }]);
    const request = keefast.received.find((m) => m.action === "keefast-copy-field")!;
    expect(request).not.toHaveProperty("url");
    expect(keefast.picked).toEqual([]);
  });

  it("copies nothing keefast doesn't have for the extension", async () => {
    expect(await client.copyFieldWithoutSite("9999", "password")).toBe(false);
  });
});

describe("generatePasswordWith", () => {
  it("asks keefast for a password overriding its settings' length and symbols", async () => {
    const password = await client.generatePasswordWith({ length: 14, symbols: false });

    expect(password).toBe("G3neratedxxxxx");
    expect(keefast.received.find(({ action }) => action === "keefast-generate-password")).toMatchObject(
      { length: 14, symbols: false },
    );
  });

  it("fails as denied when keefast can't make such a password", async () => {
    keefast.generated = undefined;

    await expect(client.generatePasswordWith({ length: 0 })).rejects.toMatchObject({
      reason: "denied",
    });
  });
});

describe("copyGenerated", () => {
  beforeEach(async () => {
    await client.pair();
  });

  it("has keefast copy a password its generator made, proving a Pairing first", async () => {
    const password = await client.generatePassword();

    expect(await client.copyGenerated(password)).toBe(true);

    expect(keefast.copiedGenerated).toEqual([password]);
    const actions = keefast.received.map(({ action }) => action);
    expect(actions.lastIndexOf("test-associate")).toBeLessThan(
      actions.indexOf("keefast-copy-generated"),
    );
  });

  it("copies nothing keefast's generator didn't make", async () => {
    expect(await client.copyGenerated("chosen by a page")).toBe(false);
    expect(keefast.copiedGenerated).toEqual([]);
  });

  it("fails unpaired, sending nothing to copy", async () => {
    store.pairings = [];

    await expect(client.copyGenerated("G3nerated!")).rejects.toMatchObject({ reason: "failed" });
    expect(keefast.received.some(({ action }) => action === "keefast-copy-generated")).toBe(false);
  });
});

describe("keefast's news", () => {
  let events: KeefastEvent[];

  beforeEach(() => {
    events = [];
    client.onEvent((event) => events.push(event));
  });

  /** The events other than the status requests found. */
  const news = () => events.filter(({ type }) => type !== "status");

  it("tells its listeners when keefast says a Vault locked or unlocked", async () => {
    await client.status();

    keefast.lock();
    await vi.waitFor(() => expect(news()).toEqual([{ type: "locked" }]));

    keefast.unlock();
    await vi.waitFor(() => expect(news()).toEqual([{ type: "locked" }, { type: "unlocked" }]));
  });

  it("hears nothing until connected: the news reaches only extensions connected", async () => {
    keefast.lock();
    await Promise.resolve();

    expect(events).toEqual([]);
    expect(keefast.connections).toBe(0);
  });

  it("answers no request with keefast's news", async () => {
    await client.pair();
    keefast.entries.set("example.com", [alice]);
    keefast.holdLogins = true;
    const entries = client.entries("https://example.com/");
    await vi.waitFor(() =>
      expect(keefast.received.some(({ action }) => action === "get-logins")).toBe(true),
    );

    keefast.announce("database-unlocked");
    await vi.waitFor(() => expect(news()).toEqual([{ type: "unlocked" }]));
    keefast.release();

    expect((await entries).map(({ uuid }) => uuid)).toEqual(["0011"]);
  });

  it("ignores other messages that answer no request", async () => {
    await client.status();

    keefast.announce("toString");
    keefast.announce("__proto__");
    keefast.announce("database-locked");

    await vi.waitFor(() => expect(news()).toEqual([{ type: "locked" }]));
  });

  it("tells its listeners when the connection to keefast ends, failing what was waiting", async () => {
    await client.pair();
    keefast.entries.set("example.com", [alice]);
    keefast.holdLogins = true;
    const entries = client.entries("https://example.com/");
    await vi.waitFor(() =>
      expect(keefast.received.some(({ action }) => action === "get-logins")).toBe(true),
    );

    keefast.disconnectAll();

    await expect(entries).rejects.toMatchObject({ reason: "not-running" });
    expect(news()).toEqual([{ type: "disconnected" }]);
  });

  it("tells its listeners the status each status request found, and a Pairing made", async () => {
    expect(await client.status()).toBe("unpaired");
    await client.pair();
    expect((await client.pairingStatus()).status).toBe("paired");
    keefast.locked = true;
    await client.status();

    expect(events.filter(({ type }) => type === "status")).toEqual([
      { type: "status", status: "unpaired" },
      { type: "status", status: "paired" },
      { type: "status", status: "paired" },
      { type: "status", status: "locked" },
    ]);
  });

  it("stops telling a listener once it stops listening", async () => {
    const heard: KeefastEvent[] = [];
    const stop = client.onEvent((event) => heard.push(event));
    stop();

    await client.status();
    keefast.lock();
    await vi.waitFor(() => expect(news()).toEqual([{ type: "locked" }]));

    expect(heard).toEqual([]);
  });
});

describe("lockVaults", () => {
  it("has keefast lock its Vaults once the extension proved its Pairing", async () => {
    const events: KeefastEvent[] = [];
    client.onEvent((event) => events.push(event));
    await client.pair();

    await client.lockVaults();

    const asked = keefast.received.map(({ action }) => action);
    expect(asked.indexOf("test-associate")).toBeLessThan(asked.indexOf("lock-database"));
    await vi.waitFor(() => expect(events).toContainEqual({ type: "locked" }));
    expect(keefast.locked).toBe(true);
    expect(await client.status()).toBe("locked");
  });

  it("asks nothing of keefast while the extension isn't paired", async () => {
    await expect(client.lockVaults()).rejects.toMatchObject({ reason: "failed" });

    expect(keefast.received.map(({ action }) => action)).not.toContain("lock-database");
    expect(keefast.locked).toBe(false);
  });

  it("fails as locked when keefast is locked already", async () => {
    await client.pair();
    keefast.locked = true;

    await expect(client.lockVaults()).rejects.toMatchObject({ reason: "locked" });
  });
});

describe("focusApp", () => {
  it("brings keefast to the front while it is locked, without a Pairing", async () => {
    keefast.locked = true;

    await client.focusApp();

    expect(keefast.focused).toBe(1);
    expect(keefast.received.map(({ action }) => action)).toEqual([
      "change-public-keys",
      "keefast-focus-app",
    ]);
  });

  it("fails as not running when keefast isn't, and starts nothing", async () => {
    keefast.running = false;

    await expect(client.focusApp()).rejects.toMatchObject({ reason: "not-running" });
    expect(keefast.focused).toBe(0);
  });
});
