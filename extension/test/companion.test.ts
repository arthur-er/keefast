import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  Companion,
  type InspectedPage,
  type PaymentFrame,
  type SiteDefaultsStore,
  type Tabs,
} from "../src/companion";
import type { CardValues } from "../src/payment";
import type { Credentials, PageFields } from "../src/forms";
import { KeefastClient, type Pairing } from "../src/keefast";
import type { FillPart } from "../src/target-fill";
import { FakeKeefast } from "./fake-keefast";

const alice = { uuid: "0011", name: "Example", username: "alice", password: "s3cret" };
const bob = { uuid: "0022", name: "Example (bob)", username: "bob", password: "hunter2" };
const carol = {
  uuid: "0033",
  name: "Example (2FA)",
  username: "carol",
  password: "pa55",
  totp: "123456",
};

const signIn: PageFields = { login: true, totp: false, newPassword: false, payment: false };
const twoFactor: PageFields = { login: false, totp: true, newPassword: false, payment: false };
const signUp: PageFields = { login: true, totp: false, newPassword: true, payment: false };

class FakeTabs implements Tabs {
  pages = new Map<number, InspectedPage>();
  /** The documents with payment fields in each tab. */
  frames = new Map<number, PaymentFrame[]>();
  /** The values filled into each document, by its id. */
  payments: { documentId: string; values: CardValues }[] = [];
  filled: { tab: number; origin: string; credentials: Credentials }[] = [];
  parts: { tab: number; origin: string; part: Exclude<FillPart, "login">; value: string }[] = [];
  newPasswords: { tab: number; origin: string; password: string }[] = [];
  allowTargetedNewPassword = true;
  async inspect(tab: number) {
    return this.pages.get(tab);
  }
  async fill(tab: number, origin: string, credentials: Credentials) {
    if (this.pages.get(tab)?.origin !== origin) return false;
    this.filled.push({ tab, origin, credentials });
    return true;
  }
  async fillPart(
    tab: number,
    origin: string,
    part: Exclude<FillPart, "login">,
    value: string,
  ) {
    if (this.pages.get(tab)?.origin !== origin) return false;
    this.parts.push({ tab, origin, part, value });
    return true;
  }
  async fillNewPassword(tab: number, origin: string, password: string) {
    const page = this.pages.get(tab);
    if (page?.origin !== origin || !page.fields.newPassword) return false;
    this.newPasswords.push({ tab, origin, password });
    return true;
  }
  async fillNewPasswordTargeted(tab: number, origin: string, password: string) {
    const page = this.pages.get(tab);
    if (page?.origin !== origin || (!page.fields.newPassword && !this.allowTargetedNewPassword)) {
      return false;
    }
    this.newPasswords.push({ tab, origin, password });
    return true;
  }
  async paymentFrames(tab: number) {
    return this.frames.get(tab) ?? [];
  }
  async fillPayment(_tab: number, frame: PaymentFrame, values: CardValues) {
    this.payments.push({ documentId: frame.documentId, values });
    return true;
  }
}

/** A page at `url`, with `fields` to fill. */
const at = (url: string, fields: PageFields): InspectedPage => ({
  url,
  origin: new URL(url).origin,
  fields,
});

const withPassword = ({ username, password }: { username: string; password: string }) => ({
  username,
  password,
});

class FakeSiteDefaults implements SiteDefaultsStore {
  byOrigin = new Map<string, string>();
  autoSet = true;
  async get(origin: string) {
    return this.byOrigin.get(origin);
  }
  async set(origin: string, uuid: string) {
    this.byOrigin.set(origin, uuid);
  }
  async clear(origin: string) {
    this.byOrigin.delete(origin);
  }
  async autoSetOnPick() {
    return this.autoSet;
  }
}

let keefast: FakeKeefast;
let tabs: FakeTabs;
let defaults: FakeSiteDefaults;
let companion: Companion;
let client: KeefastClient;

beforeEach(async () => {
  keefast = new FakeKeefast();
  keefast.entries.set("example.com", [alice]);
  tabs = new FakeTabs();
  tabs.pages.set(1, {
    url: "https://example.com/login",
    origin: "https://example.com",
    submitUrl: "https://example.com/session",
    fields: signIn,
  });
  let pairings: Pairing[] = [];
  client = new KeefastClient(keefast.connect, {
    load: async () => pairings,
    save: async (saved) => {
      pairings = saved;
    },
  });
  await client.pair();
  defaults = new FakeSiteDefaults();
  companion = new Companion(client, tabs, defaults);
});

afterEach(() => {
  vi.useRealTimers();
});

const getLoginsRequests = () => keefast.received.filter((m) => m.action === "get-logins");
const setLoginRequests = () => keefast.received.filter((m) => m.action === "set-login");

describe("from the popup", () => {
  it("lists the page's Entries without their passwords", async () => {
    const logins = await companion.entries(1);

    expect(logins).toEqual({
      entries: [
        { uuid: "0011", name: "Example", username: "alice", hasTotp: false, group: "Passwords" },
      ],
      fields: signIn,
    });
    expect(getLoginsRequests()[0]).toMatchObject({
      url: "https://example.com/login",
      submitUrl: "https://example.com/session",
    });
  });

  it("fills the Entry the user picks", async () => {
    await companion.entries(1);

    expect(await companion.fill(1, "0011")).toBe(true);
    expect(tabs.filled).toEqual([
      { tab: 1, origin: "https://example.com", credentials: withPassword(alice) },
    ]);
  });

  it("doesn't fill a page that navigated to another site after listing", async () => {
    await companion.entries(1);
    tabs.pages.set(1, at("https://evil.example/", signIn));

    expect(await companion.fill(1, "0011")).toBe(false);
    expect(tabs.filled).toEqual([]);
  });

  it("fills nothing it hasn't listed", async () => {
    expect(await companion.fill(1, "0011")).toBe(false);
    expect(tabs.filled).toEqual([]);
  });

  it("doesn't ask keefast for a page it can't fill", async () => {
    expect(await companion.entries(2)).toBeUndefined();
    expect(getLoginsRequests()).toEqual([]);
  });
});

describe("a 2FA step", () => {
  beforeEach(() => {
    keefast.entries.set("example.com", [alice, carol]);
    tabs.pages.set(1, at("https://example.com/2fa", twoFactor));
  });

  it("lists only the Entries with TOTP", async () => {
    expect(await companion.entries(1)).toEqual({
      entries: [
        {
          uuid: "0033",
          name: "Example (2FA)",
          username: "carol",
          hasTotp: true,
          group: "Passwords",
        },
      ],
      fields: twoFactor,
    });
  });

  it("is filled with the Entry's current TOTP code, asked of keefast", async () => {
    await companion.entries(1);
    keefast.entries.set("example.com", [alice, { ...carol, totp: "654321" }]);

    expect(await companion.fill(1, "0033")).toBe(true);
    expect(tabs.filled.map(({ credentials }) => credentials.totp)).toEqual(["654321"]);
    expect(keefast.received.at(-1)).toMatchObject({ action: "get-totp", uuid: "0033" });
  });

  it("is filled by the shortcut when one Entry has TOTP", async () => {
    expect(await companion.shortcut(1)).toBe("filled");
    expect(tabs.filled.map(({ credentials }) => credentials.totp)).toEqual(["123456"]);
  });

  it("isn't filled when keefast no longer gives the code, and keefast is asked again", async () => {
    await companion.entries(1);
    keefast.entries.set("example.com", [alice]);

    expect(await companion.fill(1, "0033")).toBe(false);
    expect(tabs.filled).toEqual([]);
    await companion.entries(1);
    expect(getLoginsRequests()).toHaveLength(2);
  });

  it("gets no code for a sign-in without a 2FA field", async () => {
    tabs.pages.set(1, at("https://example.com/login", signIn));
    await companion.entries(1);

    await companion.fill(1, "0033");

    expect(tabs.filled.map(({ credentials }) => credentials)).toEqual([withPassword(carol)]);
    expect(keefast.received.map((m) => m.action)).not.toContain("get-totp");
  });

  it("is filled along with the login when the form has both", async () => {
    tabs.pages.set(1, {
      url: "https://example.com/login",
      origin: "https://example.com",
      fields: { login: true, totp: true, newPassword: false, payment: false },
    });
    await companion.entries(1);

    await companion.fill(1, "0033");

    expect(tabs.filled.map(({ credentials }) => credentials)).toEqual([
      { ...withPassword(carol), totp: "123456" },
    ]);
  });
});

describe("the generator", () => {
  beforeEach(() => {
    tabs.pages.set(1, at("https://example.com/join", signUp));
  });

  it("makes a password with keefast's generator", async () => {
    expect(await companion.generate(1)).toBe("G3nerated!");
    expect(keefast.received.at(-1)).toMatchObject({ action: "generate-password" });
  });

  it("fills the password it made into the page's new password fields", async () => {
    await companion.generate(1);

    expect(await companion.fillGenerated(1)).toBe(true);
    expect(tabs.newPasswords).toEqual([
      { tab: 1, origin: "https://example.com", password: "G3nerated!" },
    ]);
  });

  it("doesn't fill a page that navigated to another site meanwhile", async () => {
    await companion.generate(1);
    tabs.pages.set(1, at("https://evil.example/", signUp));

    expect(await companion.fillGenerated(1)).toBe(false);
    expect(tabs.newPasswords).toEqual([]);
  });

  it("fills a password it made once", async () => {
    await companion.generate(1);
    await companion.fillGenerated(1);

    expect(await companion.fillGenerated(1)).toBe(false);
    expect(tabs.newPasswords).toHaveLength(1);
  });

  it("makes nothing for a page it can't fill", async () => {
    expect(await companion.generate(2)).toBeUndefined();
    expect(keefast.received.map((m) => m.action)).not.toContain("generate-password");
  });
});

describe("from the shortcut", () => {
  it("fills the page's only Entry straight away", async () => {
    expect(await companion.shortcut(1)).toBe("filled");
    expect(tabs.filled.map(({ credentials }) => credentials)).toEqual([withPassword(alice)]);
  });

  it("lets the user choose among several Entries, without asking keefast again", async () => {
    keefast.entries.set("example.com", [alice, bob]);

    expect(await companion.shortcut(1)).toBe("choose");
    expect((await companion.entries(1))?.entries).toHaveLength(2);
    expect(getLoginsRequests()).toHaveLength(1);
    expect(tabs.filled).toEqual([]);
  });

  it("shows the popup when there is nothing to fill", async () => {
    keefast.entries.clear();

    expect(await companion.shortcut(1)).toBe("choose");
  });

  it("shows the popup when keefast is locked", async () => {
    keefast.locked = true;

    expect(await companion.shortcut(1)).toBe("choose");
    expect(tabs.filled).toEqual([]);
  });
});

describe("a sign-in over several steps", () => {
  it("fills the Entry its first step filled on its password step, not asking again", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    await companion.entries(1);
    expect(await companion.fill(1, bob.uuid)).toBe(true);

    expect(await companion.shortcut(1)).toBe("filled");

    expect(tabs.filled.map(({ credentials }) => credentials)).toEqual([
      withPassword(bob),
      withPassword(bob),
    ]);
    expect(getLoginsRequests()).toHaveLength(1);
  });

  it("fills that Entry's code on its 2FA step, over the site's Main Entry", async () => {
    keefast.entries.set("example.com", [alice, carol, { ...bob, totp: "654321" }]);
    defaults.byOrigin.set("https://example.com", carol.uuid);
    await companion.entries(1);
    await companion.fill(1, bob.uuid);
    tabs.pages.set(1, at("https://example.com/2fa", twoFactor));

    expect(await companion.shortcut(1)).toBe("filled");

    expect(tabs.filled.at(-1)?.credentials).toMatchObject({ username: "bob", totp: "654321" });
  });

  it("goes back to the site's Main Entry once that sign-in is long over", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    defaults.byOrigin.set("https://example.com", alice.uuid);
    await companion.entries(1);
    await companion.fill(1, bob.uuid);
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 10 * 60_000);

    expect(await companion.shortcut(1)).toBe("filled");

    expect(tabs.filled.at(-1)?.credentials).toEqual(withPassword(alice));
  });
});

describe("from the palette's search", () => {
  beforeEach(() => {
    keefast.entries.set("other.test", [bob, carol]);
  });

  it("finds Entries in the paired Vaults for the page", async () => {
    const found = await companion.search(1, "bob");

    expect(found?.map(({ uuid }) => uuid)).toEqual(["0022"]);
    const request = keefast.received.find((m) => m.action === "keefast-search-entries")!;
    expect(request.url).toBe("https://example.com/login");
    expect(request.submitUrl).toBe("https://example.com/session");
  });

  it("doesn't ask keefast for nothing typed", async () => {
    expect(await companion.search(1, "  ")).toEqual([]);
    expect(keefast.received.some((m) => m.action === "keefast-search-entries")).toBe(false);
  });

  it("finds nothing for a page it can't fill", async () => {
    expect(await companion.search(2, "bob")).toBeUndefined();
  });

  it("fills the Entry the user picks, and tells keefast whether to add the site", async () => {
    expect(await companion.fillPicked(1, "0022", true)).toBe(true);

    expect(tabs.filled).toEqual([
      { tab: 1, origin: "https://example.com", credentials: withPassword(bob) },
    ]);
    expect(keefast.picked).toEqual([
      { uuid: "0022", url: "https://example.com/login", addUrl: true },
    ]);
  });

  it("fills a 2FA step with the code that came with the picked Entry", async () => {
    tabs.pages.set(1, at("https://example.com/2fa", twoFactor));

    expect(await companion.fillPicked(1, "0033", false)).toBe(true);

    expect(tabs.filled[0]?.credentials.totp).toBe("123456");
    expect(keefast.received.some((m) => m.action === "get-totp")).toBe(false);
  });

  it("doesn't fill a 2FA step with an Entry without TOTP", async () => {
    tabs.pages.set(1, at("https://example.com/2fa", twoFactor));

    expect(await companion.fillPicked(1, "0022", false)).toBe(false);
    expect(tabs.filled).toEqual([]);
  });

  it("fills nothing keefast doesn't give", async () => {
    expect(await companion.fillPicked(1, "9999", false)).toBe(false);
    expect(tabs.filled).toEqual([]);
  });

  it("asks keefast for the site's Entries again afterwards", async () => {
    await companion.entries(1);
    await companion.fillPicked(1, "0022", true);

    await companion.entries(1);

    expect(getLoginsRequests()).toHaveLength(2);
  });

  it("doesn't offer the picked Entry to save once signed in with it", async () => {
    await companion.fillPicked(1, "0022", false);

    await companion.submitted(
      1,
      { url: "https://example.com/login", origin: "https://example.com" },
      { username: "bob", password: "hunter2" },
    );

    expect(setLoginRequests()).toEqual([]);
  });
});

describe("a submitted login", () => {
  const loginPage = {
    url: "https://example.com/login",
    origin: "https://example.com",
    submitUrl: "https://example.com/session",
  };

  it("is offered to keefast to save", async () => {
    await companion.submitted(1, loginPage, { username: "carol", password: "pa55" });

    expect(keefast.saved).toEqual([
      expect.objectContaining({
        url: "https://example.com/login",
        submitUrl: "https://example.com/session",
        login: "carol",
        password: "pa55",
        uuid: "",
      }),
    ]);
  });

  it("isn't offered when it is the Entry just filled", async () => {
    await companion.entries(1);
    await companion.fill(1, "0011");

    await companion.submitted(1, loginPage, { username: "alice", password: "s3cret" });

    expect(setLoginRequests()).toEqual([]);
  });

  it("isn't offered when it is an Entry listed for the site", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    await companion.entries(1);

    await companion.submitted(1, loginPage, { username: "bob", password: "hunter2" });

    expect(setLoginRequests()).toEqual([]);
  });

  it("updates the Entry just filled when the user changed its password", async () => {
    await companion.entries(1);
    await companion.fill(1, "0011");

    await companion.submitted(1, loginPage, { username: "alice", password: "n3w" });

    expect(keefast.saved).toEqual([
      expect.objectContaining({ login: "alice", password: "n3w", uuid: "0011" }),
    ]);
  });

  it("is a new login under another username, even after an Entry was filled", async () => {
    await companion.entries(1);
    await companion.fill(1, "0011");

    await companion.submitted(1, loginPage, { username: "frank", password: "n3w" });

    expect(keefast.saved).toEqual([expect.objectContaining({ login: "frank", uuid: "" })]);
  });

  it("updates the Entry just filled from a password change without a username", async () => {
    await companion.entries(1);
    await companion.fill(1, "0011");

    await companion.submitted(1, loginPage, { username: "", password: "n3w", current: "typo" });

    expect(keefast.saved).toEqual([expect.objectContaining({ login: "alice", uuid: "0011" })]);
  });

  it("updates the listed Entry whose password a password change replaces", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    await companion.entries(1);

    await companion.submitted(1, loginPage, { username: "", password: "n3w", current: "hunter2" });

    expect(keefast.saved).toEqual([
      expect.objectContaining({ login: "bob", password: "n3w", uuid: "0022" }),
    ]);
  });

  it("updates the listed Entry with the same username", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    await companion.entries(1);

    await companion.submitted(1, loginPage, { username: "bob", password: "n3w" });

    expect(keefast.saved).toEqual([expect.objectContaining({ login: "bob", uuid: "0022" })]);
  });

  it("updates the site's only Entry from a password change it can't place otherwise", async () => {
    await companion.entries(1);

    await companion.submitted(1, loginPage, { username: "", password: "n3w", current: "typo" });

    expect(keefast.saved).toEqual([expect.objectContaining({ login: "alice", uuid: "0011" })]);
  });

  it("leaves the Entry to keefast for a password change on a page nothing was listed on", async () => {
    await companion.submitted(1, loginPage, { username: "", password: "n3w", current: "old" });

    expect(keefast.saved).toEqual([expect.objectContaining({ login: "", uuid: "" })]);
  });

  it("is offered once, even when submitted again", async () => {
    keefast.savesLogins = false;
    const login = { username: "carol", password: "pa55" };

    await companion.submitted(1, loginPage, login);
    await companion.submitted(1, loginPage, login);

    expect(setLoginRequests()).toHaveLength(1);
  });

  it("is compared with the Entries of the site it was submitted on only", async () => {
    await companion.entries(1);
    await companion.fill(1, "0011");
    const elsewhere = { url: "https://evil.example/login", origin: "https://evil.example" };

    await companion.submitted(1, elsewhere, { username: "alice", password: "s3cret" });

    expect(keefast.saved).toEqual([
      expect.objectContaining({ url: "https://evil.example/login", uuid: "" }),
    ]);
  });

  it("once saved, has the page's Entries asked for again", async () => {
    keefast.entries.clear();
    expect((await companion.entries(1))?.entries).toEqual([]);

    await companion.submitted(1, loginPage, { username: "carol", password: "pa55" });
    keefast.entries.set("example.com", [
      { uuid: "0033", name: "", username: "carol", password: "pa55" },
    ]);

    expect((await companion.entries(1))?.entries).toEqual([
      { uuid: "0033", name: "", username: "carol", hasTotp: false, group: "Passwords" },
    ]);
  });

  it("asks keefast nothing but to save it: never the site's Entries", async () => {
    await companion.submitted(1, loginPage, { username: "carol", password: "pa55" });

    expect(keefast.received.map(({ action }) => action)).not.toContain("get-logins");
  });

  it("takes the username a sign-in's first step submitted, on its password step", async () => {
    companion.usernameStep(1, "https://example.com", "carol@example.com");

    await companion.submitted(1, loginPage, { username: "", password: "pa55" });

    expect(keefast.saved).toEqual([
      expect.objectContaining({ login: "carol@example.com", password: "pa55", uuid: "" }),
    ]);
  });

  it("updates the listed Entry with the first step's username on a 2-step password change", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    await companion.entries(1);
    companion.usernameStep(1, "https://example.com", "bob");

    await companion.submitted(1, loginPage, { username: "", password: "n3w" });

    expect(keefast.saved).toEqual([
      expect.objectContaining({ login: "bob", password: "n3w", uuid: "0022" }),
    ]);
  });

  it("isn't offered on a 2-step sign-in with a listed Entry", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    await companion.entries(1);
    companion.usernameStep(1, "https://example.com", "bob");

    await companion.submitted(1, loginPage, { username: "", password: "hunter2" });

    expect(setLoginRequests()).toEqual([]);
  });

  it("asks keefast nothing when a first step submits its username", async () => {
    const before = keefast.received.length;

    companion.usernameStep(1, "https://example.com", "carol@example.com");

    expect(keefast.received).toHaveLength(before);
  });

  it("doesn't take a first step's username from another site, or once the tab has moved on", async () => {
    companion.usernameStep(1, "https://elsewhere.example", "mallory");
    companion.usernameStep(2, "https://example.com", "mallory");
    await companion.submitted(1, loginPage, { username: "", password: "pa55" });

    companion.usernameStep(1, "https://example.com", "carol");
    companion.navigated(1, "https://other.example");
    await companion.submitted(1, loginPage, { username: "", password: "pa56" });

    companion.usernameStep(1, "https://example.com", "carol");
    companion.navigated(1);
    await companion.submitted(1, loginPage, { username: "", password: "pa57" });

    expect(keefast.saved.map(({ login }) => login)).toEqual(["", "", ""]);
  });

  it("forgets a first step's username after a few minutes", async () => {
    vi.useFakeTimers();
    companion.usernameStep(1, "https://example.com", "carol");
    vi.advanceTimersByTime(6 * 60_000);
    vi.useRealTimers();

    await companion.submitted(1, loginPage, { username: "", password: "pa55" });

    expect(keefast.saved).toEqual([expect.objectContaining({ login: "" })]);
  });

  it("can't be saved while keefast is locked", async () => {
    keefast.locked = true;

    await expect(
      companion.submitted(1, loginPage, { username: "carol", password: "pa55" }),
    ).rejects.toMatchObject({ reason: "locked" });
  });
});

describe("filling a Card", () => {
  const visa = {
    uuid: "c0de",
    name: "Company Visa",
    group: "Work",
    values: {
      "cc-number": "4111 1111 1111 1111",
      "cc-name": "Ada Lovelace",
      "cc-exp": "08/31",
      "cc-csc": "737",
    },
  };
  const checkout = "https://shop.test/checkout";
  const psp = "https://js.payments.test";
  const frame = (
    documentId: string,
    url: string,
    tokens: PaymentFrame["tokens"],
  ): PaymentFrame => ({ documentId, frameId: Number(documentId.length), url, origin: new URL(url).origin, tokens });

  beforeEach(() => {
    keefast.cards = [visa];
    tabs.pages.set(2, at(checkout, { login: false, totp: false, newPassword: false, payment: true }));
  });

  it("lists the Entries with a Card, all of them for nothing typed, without their values", async () => {
    keefast.cards = [visa, { ...visa, uuid: "beef", name: "Nubank", values: {} }];

    const all = await companion.cards(2, "");
    expect(all?.map(({ name }) => name)).toEqual(["Company Visa", "Nubank"]);
    expect(JSON.stringify(all)).not.toMatch(/4111|737|Ada/);
    expect((await companion.cards(2, "nu"))?.map(({ name }) => name)).toEqual(["Nubank"]);
  });

  it("fills the page's own fields, each with only what it takes", async () => {
    tabs.frames.set(2, [frame("top", checkout, ["cc-name", "cc-number", "cc-exp-month", "cc-exp-year"])]);

    expect(await companion.fillCard(2, "c0de")).toBe(true);

    expect(tabs.payments).toEqual([
      {
        documentId: "top",
        values: {
          "cc-name": "Ada Lovelace",
          "cc-number": "4111 1111 1111 1111",
          "cc-exp-month": "08/2031",
          "cc-exp-year": "08/2031",
        },
      },
    ]);
    expect(JSON.stringify(tabs.payments)).not.toContain("737");
    expect(keefast.filledForms).toEqual([{ uuid: "c0de", url: checkout, frameUrl: checkout }]);
  });

  it("fills the frame the user clicked in, and no frame from another origin", async () => {
    tabs.frames.set(2, [
      frame("top", checkout, ["cc-name"]),
      frame("number", `${psp}/number`, ["cc-number"]),
      frame("cvc", `${psp}/cvc`, ["cc-csc"]),
      frame("ad", "https://ads.test/banner", ["cc-number", "cc-csc"]),
    ]);

    await companion.fillCard(2, "c0de", { url: `${psp}/number`, origin: psp });

    expect(tabs.payments.map(({ documentId }) => documentId)).toEqual(["top", "number", "cvc"]);
    expect(tabs.payments.find(({ documentId }) => documentId === "cvc")?.values).toEqual({
      "cc-csc": "737",
    });
    expect(keefast.filledForms).toEqual([
      { uuid: "c0de", url: checkout, frameUrl: `${psp}/number` },
    ]);
  });

  it("fills no frame from another origin when the user clicked in the page", async () => {
    tabs.frames.set(2, [frame("number", `${psp}/number`, ["cc-number", "cc-csc"])]);

    expect(await companion.fillCard(2, "c0de")).toBe(false);

    expect(tabs.payments).toEqual([]);
    // keefast wasn't even asked: the values had nowhere to go.
    expect(keefast.filledForms).toEqual([]);
  });

  it("fills nothing with a Card keefast won't give the site or the frame", async () => {
    tabs.frames.set(2, [frame("top", checkout, ["cc-number"]), frame("f", `${psp}/f`, ["cc-number"])]);
    keefast.cards = [{ ...visa, denied: ["js.payments.test"] }];

    expect(await companion.fillCard(2, "c0de", { url: `${psp}/f`, origin: psp })).toBe(false);
    expect(await companion.fillCard(2, "c0de")).toBe(true);
    expect(tabs.payments.map(({ documentId }) => documentId)).toEqual(["top"]);
  });

  it("isn't filled by the shortcut, even with a Main Entry for the site", async () => {
    keefast.entries.set("shop.test", [alice, bob]);
    defaults.byOrigin.set("https://shop.test", alice.uuid);

    expect(await companion.shortcut(2)).toBe("choose");
    expect(tabs.filled).toEqual([]);
    expect(tabs.payments).toEqual([]);
  });
});

describe("a site's Main Entry", () => {
  const dave = {
    uuid: "0044",
    name: "Example (2FA alt)",
    username: "dave",
    password: "pw4",
    totp: "654321",
  };

  beforeEach(() => {
    keefast.entries.set("example.com", [alice, bob]);
  });

  it("is the first Entry the user picks among several, and the shortcut fills it from then on", async () => {
    await companion.entries(1);
    expect(await companion.fill(1, bob.uuid)).toBe(true);
    expect(defaults.byOrigin.get("https://example.com")).toBe(bob.uuid);

    tabs.filled = [];
    expect(await companion.shortcut(1)).toBe("filled");
    expect(tabs.filled.map(({ credentials }) => credentials)).toEqual([withPassword(bob)]);
  });

  it("stays when the user picks another Entry, which fills for this sign-in only", async () => {
    defaults.byOrigin.set("https://example.com", bob.uuid);
    await companion.entries(1);

    expect(await companion.fill(1, alice.uuid)).toBe(true);

    expect(tabs.filled.map(({ credentials }) => credentials)).toEqual([withPassword(alice)]);
    expect(defaults.byOrigin.get("https://example.com")).toBe(bob.uuid);
  });

  it("is listed first, and named as the Main Entry", async () => {
    defaults.byOrigin.set("https://example.com", bob.uuid);

    const listed = await companion.entries(1);

    expect(listed?.mainEntry).toBe(bob.uuid);
    expect(listed?.entries.map(({ uuid }) => uuid)).toEqual([bob.uuid, alice.uuid]);
  });

  it("isn't remembered for a site with a single Entry", async () => {
    keefast.entries.set("example.com", [alice]);
    await companion.entries(1);

    expect(await companion.fill(1, alice.uuid)).toBe(true);

    expect(defaults.byOrigin.has("https://example.com")).toBe(false);
  });

  it("is never remembered from a pick when the user turned that off, but can still be pinned and unpinned", async () => {
    defaults.autoSet = false;
    await companion.entries(1);

    expect(await companion.fill(1, bob.uuid)).toBe(true);
    expect(defaults.byOrigin.has("https://example.com")).toBe(false);
    // Long after this sign-in, whose next steps would fill Bob again.
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 10 * 60_000);
    expect(await companion.shortcut(1)).toBe("choose");

    // Explicit pin works even with autoSetMainOnPick off.
    await companion.setMainEntry(1, bob.uuid);
    expect((await companion.entries(1))?.mainEntry).toBe(bob.uuid);
    expect(await companion.shortcut(1)).toBe("filled");
    expect(tabs.filled.at(-1)?.credentials).toEqual(withPassword(bob));

    // Explicit unpin clears the Main Entry, and picking again still does not auto-set it.
    await companion.setMainEntry(1, null);
    expect(defaults.byOrigin.has("https://example.com")).toBe(false);
    vi.setSystemTime(Date.now() + 10 * 60_000);
    expect(await companion.shortcut(1)).toBe("choose");
    await companion.entries(1);
    await companion.fill(1, alice.uuid);
    expect(defaults.byOrigin.has("https://example.com")).toBe(false);
  });

  it("is ignored when keefast no longer gives it for the site", async () => {
    defaults.byOrigin.set("https://example.com", "deadbeef");

    expect(await companion.shortcut(1)).toBe("choose");
    expect(tabs.filled).toEqual([]);
    const listed = await companion.entries(1);
    expect(listed?.mainEntry).toBeUndefined();
    expect(listed?.entries.map(({ uuid }) => uuid)).toEqual([alice.uuid, bob.uuid]);

    // With only one Entry matching, a stale UUID still falls back to normal single-Entry auto-fill.
    keefast.entries.set("example.com", [alice]);
    // Clear the 2-minute cache by using another tab.
    tabs.pages.set(3, at("https://example.com/login", signIn));
    expect(await companion.shortcut(3)).toBe("filled");
    expect(tabs.filled.at(-1)?.credentials).toEqual(withPassword(alice));
  });

  it("replaces a remembered UUID keefast no longer gives the site with the next pick", async () => {
    defaults.byOrigin.set("https://example.com", "deadbeef");
    await companion.entries(1);

    expect(await companion.fill(1, bob.uuid)).toBe(true);

    expect(defaults.byOrigin.get("https://example.com")).toBe(bob.uuid);
  });

  it("is the Entry picked from search on a site with several, once the site is added to it", async () => {
    keefast.entries.set("other.test", [carol]);
    await companion.entries(1);

    expect(await companion.fillPicked(1, carol.uuid, true)).toBe(true);

    expect(defaults.byOrigin.get("https://example.com")).toBe(carol.uuid);
  });

  it("isn't an Entry picked from search without adding the site to it, as keefast won't list it there", async () => {
    keefast.entries.set("other.test", [carol]);
    await companion.entries(1);

    expect(await companion.fillPicked(1, carol.uuid, false)).toBe(true);

    expect(defaults.byOrigin.has("https://example.com")).toBe(false);
  });

  it("isn't filled when the user asks to fill only one field of it and it has none", async () => {
    defaults.byOrigin.set("https://example.com", alice.uuid);

    expect(await companion.shortcut(1, "totp")).toBe("choose");
    expect(tabs.parts).toEqual([]);
  });

  it("is filled on a 2FA step when several Entries have TOTP", async () => {
    keefast.entries.set("example.com", [carol, dave]);
    tabs.pages.set(1, at("https://example.com/2fa", twoFactor));
    defaults.byOrigin.set("https://example.com", dave.uuid);

    expect(await companion.shortcut(1)).toBe("filled");
    expect(tabs.filled.map(({ credentials }) => credentials.totp)).toEqual(["654321"]);
  });

  it("isn't filled on a 2FA step when it has no TOTP, so the user chooses", async () => {
    keefast.entries.set("example.com", [alice, carol, dave]);
    tabs.pages.set(1, at("https://example.com/2fa", twoFactor));
    defaults.byOrigin.set("https://example.com", alice.uuid);

    expect(await companion.shortcut(1)).toBe("choose");
    expect(tabs.filled).toEqual([]);
  });
});

describe("the context menu's fills and copies", () => {
  beforeEach(() => {
    keefast.entries.set("example.com", [carol]);
  });

  it("fills only the username, the password or the TOTP code", async () => {
    expect(await companion.shortcut(1, "username")).toBe("filled");
    expect(await companion.shortcut(1, "password")).toBe("filled");
    expect(await companion.shortcut(1, "totp")).toBe("filled");

    expect(tabs.parts).toEqual([
      { tab: 1, origin: "https://example.com", part: "username", value: "carol" },
      { tab: 1, origin: "https://example.com", part: "password", value: "pa55" },
      { tab: 1, origin: "https://example.com", part: "totp", value: "123456" },
    ]);
    expect(tabs.filled).toEqual([]);
  });

  it("has keefast copy a field of the site's Main Entry, filling nothing", async () => {
    keefast.entries.set("example.com", [alice, carol]);
    defaults.byOrigin.set("https://example.com", carol.uuid);

    expect(await companion.copy(1, "username")).toBe("copied");
    expect(await companion.copy(1, "password")).toBe("copied");
    expect(await companion.copy(1, "totp")).toBe("copied");

    expect(keefast.copied).toEqual([
      { uuid: carol.uuid, field: "username", value: "carol" },
      { uuid: carol.uuid, field: "password", value: "pa55" },
      { uuid: carol.uuid, field: "totp", value: "123456" },
    ]);
    expect(tabs.filled).toEqual([]);
    expect(tabs.parts).toEqual([]);
  });

  it("asks the user to choose among several Entries, and the one chosen may become the Main Entry", async () => {
    keefast.entries.set("example.com", [alice, bob]);

    expect(await companion.copy(1, "password")).toBe("choose");
    expect(keefast.copied).toEqual([]);
    expect(await companion.copyListed(1, bob.uuid, "password")).toBe(true);
    expect(keefast.copied).toEqual([{ uuid: bob.uuid, field: "password", value: "hunter2" }]);
    // Choosing to copy is a pick like choosing to fill.
    expect(defaults.byOrigin.get("https://example.com")).toBe(bob.uuid);
  });

  it("gives the site an Entry picked from search before keefast copies it", async () => {
    keefast.entries.set("other.test", [carol]);

    expect(await companion.copyPicked(1, carol.uuid, "totp", true)).toBe(true);
    expect(keefast.picked).toEqual([
      { uuid: carol.uuid, url: "https://example.com/login", addUrl: true },
    ]);
    expect(keefast.copied).toEqual([{ uuid: carol.uuid, field: "totp", value: "123456" }]);
  });
});

describe("forgetting everything at once", () => {
  it("drops the Entries listed and the passwords made for every tab, filling none of them", async () => {
    tabs.pages.set(2, at("https://example.com/join", signUp));
    await companion.entries(1);
    await companion.generate(2);

    companion.forgetAll();

    expect(await companion.fill(1, "0011")).toBe(false);
    expect(await companion.fillGenerated(2)).toBe(false);
    expect(tabs.filled).toEqual([]);
    expect(tabs.newPasswords).toEqual([]);
  });

  it("asks keefast again for the page's Entries next time", async () => {
    await companion.entries(1);

    companion.forgetAll();
    await companion.entries(1);

    expect(getLoginsRequests()).toHaveLength(2);
    expect(await companion.fill(1, "0011")).toBe(true);
  });
});

describe("the popup's search, quick-copy and generator", () => {
  beforeEach(() => {
    keefast.entries.set("example.com", [alice, bob]);
    keefast.entries.set("other.test", [{ ...carol, group: "Work / Email" }]);
  });

  it("asks keefast again for the site's Entries when the user refreshes", async () => {
    await companion.entries(1);
    await companion.entries(1);
    expect(getLoginsRequests()).toHaveLength(1);

    await companion.entries(1, { refresh: true });

    expect(getLoginsRequests()).toHaveLength(2);
  });

  it("has keefast copy several fields of a site's Entry in turn, bringing no value here", async () => {
    await companion.entries(1);

    expect(await companion.copyForSite(1, "0022", "username")).toBe(true);
    expect(await companion.copyForSite(1, "0022", "password")).toBe(true);

    expect(keefast.copied).toEqual([
      { uuid: "0022", field: "username", value: "bob" },
      { uuid: "0022", field: "password", value: "hunter2" },
    ]);
    expect(getLoginsRequests()).toHaveLength(1);
    const sent = keefast.received.filter(({ action }) => action === "keefast-copy-field");
    expect(sent.every(({ url }) => url === "https://example.com/login")).toBe(true);
  });

  it("copies nothing from an Entry not listed for the site", async () => {
    await companion.entries(1);

    expect(await companion.copyForSite(1, "0033", "password")).toBe(false);
    expect(keefast.copied).toEqual([]);
  });

  it("searches for the page's site on a page it can fill", async () => {
    const found = await companion.find(1, "carol");

    expect(found.map(({ uuid }) => uuid)).toEqual(["0033"]);
    const request = keefast.received.find((m) => m.action === "keefast-search-entries")!;
    expect(request.url).toBe("https://example.com/login");
  });

  it("searches naming no site on a tab it can't fill, such as a new tab page", async () => {
    const found = await companion.find(2, "carol");

    expect(found).toEqual([
      expect.objectContaining({ uuid: "0033", group: "Work / Email", vault: "Personal" }),
    ]);
    const request = keefast.received.find((m) => m.action === "keefast-search-entries")!;
    expect(request).not.toHaveProperty("url");
    expect(JSON.stringify(found)).not.toContain("pa55");
  });

  it("doesn't ask keefast for nothing typed", async () => {
    expect(await companion.find(2, "  ")).toEqual([]);
    expect(keefast.received.some((m) => m.action === "keefast-search-entries")).toBe(false);
  });

  it("has keefast copy a found Entry's field naming no site, and gives it to no site", async () => {
    expect(await companion.copyFound("0033", "totp")).toBe(true);

    expect(keefast.copied).toEqual([{ uuid: "0033", field: "totp", value: "123456" }]);
    expect(keefast.picked).toEqual([]);
  });

  it("makes a password on a tab it can't fill, for the user to copy, keeping none to fill", async () => {
    expect(await companion.generateAnywhere(2)).toBe("G3nerated!");
    expect(await companion.fillGenerated(2)).toBe(false);

    expect(await companion.copyGenerated("G3nerated!")).toBe(true);
    expect(keefast.copiedGenerated).toEqual(["G3nerated!"]);
  });

  it("asks keefast for a password of the length and symbols the palette chose, to fill it", async () => {
    tabs.pages.set(1, at("https://example.com/sign-up", signUp));

    const password = await companion.generate(1, { length: 16, symbols: false });

    expect(password).toBe("G3neratedxxxxxxx");
    const asked = keefast.received.find(({ action }) => action === "keefast-generate-password");
    expect(asked).toMatchObject({ length: 16, symbols: false });
    expect(await companion.fillGenerated(1)).toBe(true);
    expect(tabs.newPasswords.at(-1)?.password).toBe("G3neratedxxxxxxx");
  });

  it("keeps a password made on a page it can fill, to fill it", async () => {
    tabs.pages.set(1, at("https://example.com/sign-up", signUp));

    expect(await companion.generateAnywhere(1)).toBe("G3nerated!");
    expect(await companion.fillGenerated(1)).toBe(true);
  });
});

describe("copying the TOTP code after filling a login", () => {
  let copyTotp: boolean;

  beforeEach(() => {
    copyTotp = true;
    keefast.entries.set("example.com", [alice, carol]);
    companion = new Companion(client, tabs, defaults, { copyTotpOnFill: async () => copyTotp });
  });

  it("has keefast copy the Entry's code after its login is filled, when the user turned it on", async () => {
    await companion.entries(1);

    expect(await companion.fill(1, "0033")).toBe(true);

    expect(tabs.filled).toEqual([
      { tab: 1, origin: "https://example.com", credentials: withPassword(carol) },
    ]);
    expect(keefast.copied).toEqual([{ uuid: "0033", field: "totp", value: "123456" }]);
  });

  it("copies nothing while the setting is off, as it is until the user turns it on", async () => {
    copyTotp = false;
    await companion.entries(1);

    expect(await companion.fill(1, "0033")).toBe(true);
    expect(keefast.copied).toEqual([]);

    const unset = new Companion(client, tabs, defaults);
    await unset.entries(1);
    expect(await unset.fill(1, "0033")).toBe(true);
    expect(keefast.copied).toEqual([]);
  });

  it("leaves the clipboard alone when the page has a 2FA field on this step, which is filled", async () => {
    tabs.pages.set(1, at("https://example.com/login", { ...signIn, totp: true }));
    await companion.entries(1);

    expect(await companion.fill(1, "0033")).toBe(true);

    expect(tabs.filled[0]!.credentials.totp).toBe("123456");
    expect(keefast.copied).toEqual([]);
  });

  it("copies nothing for an Entry without TOTP, nor for one field filled alone", async () => {
    await companion.entries(1);
    expect(await companion.fill(1, "0011")).toBe(true);
    await companion.entries(1);
    expect(await companion.fill(1, "0033", { part: "password" })).toBe(true);

    expect(keefast.copied).toEqual([]);
  });

  it("copies the code of an Entry the shortcut fills", async () => {
    keefast.entries.set("example.com", [carol]);

    expect(await companion.shortcut(1)).toBe("filled");

    expect(keefast.copied).toEqual([{ uuid: "0033", field: "totp", value: "123456" }]);
  });

  it("copies the code of an Entry picked from search, once it is given to the site", async () => {
    keefast.entries.set("example.com", []);
    keefast.entries.set("other.test", [carol]);

    expect(await companion.fillPicked(1, "0033", false)).toBe(true);

    expect(keefast.copied).toEqual([{ uuid: "0033", field: "totp", value: "123456" }]);
    const copy = keefast.received.find(({ action }) => action === "keefast-copy-field")!;
    expect(copy.url).toBe("https://example.com/login");
  });

  it("still fills when keefast copies nothing", async () => {
    await companion.entries(1);
    keefast.entries.set("example.com", [alice]);

    expect(await companion.fill(1, "0033")).toBe(true);
    expect(keefast.copied).toEqual([]);
  });
});
