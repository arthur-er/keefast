import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  Companion,
  type InspectedPage,
  type PaymentFrame,
  type SiteDefaultsStore,
  type Tabs,
} from "../src/companion";
import {
  CONTEXT_MENU_ITEMS,
  MENU_IDS,
  type ContextMenuDeps,
  type OpenPaletteOptions,
  handleContextMenuClick,
} from "../src/context-menu";
import type { Credentials, PageFields } from "../src/forms";
import { KeefastClient, type Pairing } from "../src/keefast";
import type { PaletteMode } from "../src/messages";
import type { CardValues } from "../src/payment";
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

class FakeTabs implements Tabs {
  pages = new Map<number, InspectedPage>();
  filled: { tab: number; origin: string; credentials: Credentials }[] = [];
  parts: { tab: number; origin: string; part: Exclude<FillPart, "login">; value: string }[] = [];
  newPasswords: { tab: number; origin: string; password: string }[] = [];
  canFillTargetedNewPassword = true;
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
    if (page?.origin !== origin || !this.canFillTargetedNewPassword) return false;
    this.newPasswords.push({ tab, origin, password });
    return true;
  }
  async paymentFrames(): Promise<PaymentFrame[]> {
    return [];
  }
  async fillPayment(_tab: number, _frame: PaymentFrame, _values: CardValues): Promise<boolean> {
    return false;
  }
}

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
let client: KeefastClient;
let tabs: FakeTabs;
let defaults: FakeSiteDefaults;
let companion: Companion;
let capturedTargets: number[];
let openedPalettes: { tab: number; mode: PaletteMode; options?: OpenPaletteOptions }[];
let openedPopup: number;
let shownCopied: boolean[];
let deps: ContextMenuDeps;

beforeEach(async () => {
  keefast = new FakeKeefast();
  keefast.entries.set("example.com", [carol]);
  tabs = new FakeTabs();
  tabs.pages.set(1, {
    url: "https://example.com/login",
    origin: "https://example.com",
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
  capturedTargets = [];
  openedPalettes = [];
  openedPopup = 0;
  shownCopied = [];
  deps = {
    companion,
    status: () => client.status().catch(() => "failed" as const),
    captureTarget: async (tab) => {
      capturedTargets.push(tab);
    },
    openPalette: async (tab, mode, options) => {
      openedPalettes.push({ tab, mode, options });
      return true;
    },
    openPopup: async () => {
      openedPopup += 1;
    },
    showCopied: async (_tab, copied) => {
      shownCopied.push(copied);
    },
  };
});

describe("CONTEXT_MENU_ITEMS", () => {
  it("offers every item, only in web pages", () => {
    const ids = CONTEXT_MENU_ITEMS.filter((item) => item.type !== "separator").map(
      (item) => item.id,
    );
    expect(ids).toEqual([
      MENU_IDS.choose,
      MENU_IDS.fill,
      MENU_IDS.fillUsername,
      MENU_IDS.fillPassword,
      MENU_IDS.fillTotp,
      MENU_IDS.generate,
      MENU_IDS.fillCard,
      MENU_IDS.copyUsername,
      MENU_IDS.copyPassword,
      MENU_IDS.copyTotp,
    ]);
    for (const item of CONTEXT_MENU_ITEMS) {
      expect(item.documentUrlPatterns).toEqual(["http://*/*", "https://*/*"]);
    }
  });
});

describe("handleContextMenuClick", () => {
  it("choosing an Entry always opens the command palette, filling nothing and keeping the Main Entry", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    defaults.byOrigin.set("https://example.com", alice.uuid);

    await handleContextMenuClick(MENU_IDS.choose, 1, undefined, deps);

    expect(tabs.filled).toEqual([]);
    expect(openedPalettes).toEqual([{ tab: 1, mode: "entries", options: undefined }]);
    expect(defaults.byOrigin.get("https://example.com")).toBe(alice.uuid);
  });

  it("filling the sign-in fills the site's only Entry", async () => {
    await handleContextMenuClick(MENU_IDS.fill, 1, undefined, deps);
    expect(tabs.filled.map(({ credentials }) => credentials)).toEqual([
      { username: "carol", password: "pa55" },
    ]);
    expect(openedPalettes).toEqual([]);
  });

  it("filling the sign-in opens the palette on a site with several Entries", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    await handleContextMenuClick(MENU_IDS.fill, 1, undefined, deps);
    expect(tabs.filled).toEqual([]);
    expect(openedPalettes).toEqual([{ tab: 1, mode: "entries", options: undefined }]);
  });

  it("filling the sign-in fills the Main Entry of a site with several, leaving it the Main Entry", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    defaults.byOrigin.set("https://example.com", bob.uuid);

    await handleContextMenuClick(MENU_IDS.fill, 1, undefined, deps);

    expect(tabs.filled.map(({ credentials }) => credentials)).toEqual([
      { username: "bob", password: "hunter2" },
    ]);
    expect(openedPalettes).toEqual([]);
    expect(defaults.byOrigin.get("https://example.com")).toBe(bob.uuid);
  });

  it("filling one field fills only that field, into the input the user right-clicked", async () => {
    await handleContextMenuClick(MENU_IDS.fillUsername, 1, undefined, deps);
    await handleContextMenuClick(MENU_IDS.fillPassword, 1, undefined, deps);
    await handleContextMenuClick(MENU_IDS.fillTotp, 1, undefined, deps);

    expect(capturedTargets).toEqual([1, 1, 1]);
    expect(tabs.parts).toEqual([
      { tab: 1, origin: "https://example.com", part: "username", value: "carol" },
      { tab: 1, origin: "https://example.com", part: "password", value: "pa55" },
      { tab: 1, origin: "https://example.com", part: "totp", value: "123456" },
    ]);
    expect(tabs.filled).toEqual([]);
  });

  it("filling one field on a site with several Entries and no Main Entry opens the palette for that field", async () => {
    keefast.entries.set("example.com", [alice, bob]);

    await handleContextMenuClick(MENU_IDS.fillPassword, 1, undefined, deps);

    expect(capturedTargets).toEqual([1]);
    expect(openedPalettes).toEqual([
      { tab: 1, mode: "entries", options: { fillPart: "password" } },
    ]);
  });

  it("generating fills a new password at once, or opens the palette when nothing takes it", async () => {
    await handleContextMenuClick(MENU_IDS.generate, 1, undefined, deps);
    expect(tabs.newPasswords).toEqual([
      { tab: 1, origin: "https://example.com", password: "G3nerated!" },
    ]);
    expect(openedPalettes).toEqual([]);

    tabs.canFillTargetedNewPassword = false;
    await handleContextMenuClick(MENU_IDS.generate, 1, undefined, deps);
    expect(openedPalettes).toEqual([{ tab: 1, mode: "generate", options: undefined }]);
  });

  it("filling a Card always opens the palette for Cards, with the frame right-clicked in, even with a Main Entry", async () => {
    defaults.byOrigin.set("https://example.com", carol.uuid);

    await handleContextMenuClick(MENU_IDS.fillCard, 1, "https://js.stripe.com/v3/card", deps);

    expect(tabs.filled).toEqual([]);
    expect(openedPalettes).toEqual([
      {
        tab: 1,
        mode: "payment",
        options: {
          frame: { url: "https://js.stripe.com/v3/card", origin: "https://js.stripe.com" },
        },
      },
    ]);
  });

  it("copying has keefast copy a field of the site's Entry, filling nothing, and shows it did", async () => {
    await handleContextMenuClick(MENU_IDS.copyUsername, 1, undefined, deps);
    await handleContextMenuClick(MENU_IDS.copyPassword, 1, undefined, deps);
    await handleContextMenuClick(MENU_IDS.copyTotp, 1, undefined, deps);

    expect(keefast.copied).toEqual([
      { uuid: carol.uuid, field: "username", value: "carol" },
      { uuid: carol.uuid, field: "password", value: "pa55" },
      { uuid: carol.uuid, field: "totp", value: "123456" },
    ]);
    expect(shownCopied).toEqual([true, true, true]);
    expect(tabs.filled).toEqual([]);
    expect(tabs.parts).toEqual([]);
    expect(openedPalettes).toEqual([]);
  });

  it("copying an empty field shows nothing was copied", async () => {
    keefast.entries.set("example.com", [{ ...alice, username: "" }]);

    await handleContextMenuClick(MENU_IDS.copyUsername, 1, undefined, deps);

    expect(keefast.copied).toEqual([]);
    expect(shownCopied).toEqual([false]);
  });

  it("copying on a site with several Entries and no Main Entry opens the palette to choose", async () => {
    keefast.entries.set("example.com", [alice, bob]);

    await handleContextMenuClick(MENU_IDS.copyPassword, 1, undefined, deps);

    expect(keefast.copied).toEqual([]);
    expect(openedPalettes).toEqual([{ tab: 1, mode: "copy", options: { copyField: "password" } }]);
  });

  it("copying the Main Entry's field on a site with several copies it without asking", async () => {
    keefast.entries.set("example.com", [alice, bob]);
    defaults.byOrigin.set("https://example.com", bob.uuid);

    await handleContextMenuClick(MENU_IDS.copyPassword, 1, undefined, deps);

    expect(keefast.copied).toEqual([{ uuid: bob.uuid, field: "password", value: "hunter2" }]);
    expect(openedPalettes).toEqual([]);
  });

  it("a locked keefast opens the popup, to say why, rather than the palette", async () => {
    keefast.locked = true;
    const capture = vi.spyOn(deps, "captureTarget");

    await handleContextMenuClick(MENU_IDS.choose, 1, undefined, deps);

    expect(openedPopup).toBe(1);
    expect(openedPalettes).toEqual([]);
    expect(capture).not.toHaveBeenCalled();
  });
});
