// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EntrySummary } from "../src/companion";
import type { PageFields } from "../src/forms";
import type { FoundEntry, Status } from "../src/keefast";
import type { Answer, Answers, PopupMessage, Request } from "../src/messages";

/** What the service worker answers the popup, by request. */
type Answering = { [T in Request["type"]]?: () => Answers[T] };

const sendMessage = vi.fn();
/** What the popup listens to from the service worker. */
const popupListeners = vi.hoisted(() => new Set<(message: unknown) => void>());

vi.mock("wxt/browser", () => ({
  browser: {
    runtime: {
      sendMessage,
      onMessage: {
        addListener: (listener: (message: unknown) => void) => popupListeners.add(listener),
        removeListener: (listener: (message: unknown) => void) => popupListeners.delete(listener),
      },
    },
    tabs: { query: async () => [{ id: 1, url: "https://example.com/login" }] },
    permissions: { contains: async () => false },
  },
}));

/** What the popup's settings stored, by key. */
const stored = vi.hoisted(() => new Map<string, unknown>());

vi.mock("wxt/utils/storage", () => ({
  storage: {
    defineItem: <T,>(key: string, { fallback }: { fallback: T }) => ({
      getValue: async () => (stored.has(key) ? (stored.get(key) as T) : fallback),
      setValue: async (value: T) => {
        stored.set(key, value);
      },
    }),
  },
}));

// React tells apart tests that wait for its updates with act().
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { Popup } = await import("../src/entrypoints/popup/Popup");

const fields: PageFields = {
  login: true,
  password: true,
  totp: false,
  newPassword: false,
  payment: false,
};
const personal: EntrySummary = {
  uuid: "0011",
  name: "Personal",
  username: "alice",
  hasTotp: false,
  group: "Passwords",
};
const work: EntrySummary = { uuid: "0022", name: "Work", username: "bob", hasTotp: false, group: "Work" };

let container: HTMLDivElement;
let root: Root;

beforeEach(() => {
  sendMessage.mockReset();
  stored.clear();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(async () => {
  await act(async () => root.unmount());
  container.remove();
});

function answering(answers: Answering) {
  sendMessage.mockImplementation(async (request: Request): Promise<Answer<unknown>> => {
    const answer = answers[request.type] as (() => unknown) | undefined;
    return answer ? { ok: true, value: answer() } : { ok: false, reason: "failed" };
  });
}

async function openPopup() {
  await act(async () => root.render(<Popup />));
}

function button(label: string): HTMLButtonElement | undefined {
  return Array.from(container.querySelectorAll("button")).find(
    (button) => button.textContent?.trim() === label,
  );
}

describe("the popup with several Vaults open", () => {
  it("offers to pair the Vault keefast shows beside the paired Vaults' Entries", async () => {
    let workPaired = false;
    answering({
      status: () => ({ status: "paired", unpairedVault: !workPaired }),
      entries: () => ({ entries: workPaired ? [personal, work] : [personal], fields }),
      pair: () => {
        workPaired = true;
        return null;
      },
    });

    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));
    expect(container.textContent).toContain("keefast shows a Vault this browser isn't paired with.");

    await act(async () => button("Pair")!.click());

    await vi.waitFor(() => expect(container.textContent).toContain("Work"));
    expect(container.textContent).toContain("Personal");
    expect(button("Pair")).toBeUndefined();
  });

  it("offers to pair the Vault keefast shows on a page it can't fill", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: true }),
      entries: () => null,
    });

    await openPopup();

    await vi.waitFor(() => expect(container.textContent).toContain("keefast can't fill this page."));
    expect(button("Pair")).toBeDefined();
  });

  it("offers no Pair once the Vault keefast shows is paired", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
    });

    await openPopup();

    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));
    expect(button("Pair")).toBeUndefined();
  });
});

describe("the popup's Main Entry", () => {
  function entryNames(): string[] {
    return Array.from(container.querySelectorAll("button[aria-label^='Pin '], button[aria-label^='Unpin ']"))
      .map((button) => button.getAttribute("aria-label")!.replace(/^(Unpin|Pin) | as Main Entry$/g, ""));
  }

  it("lists the site's Main Entry first, with a Main badge", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal, work], fields, mainEntry: "0022" }),
    });

    await openPopup();

    await vi.waitFor(() => expect(container.textContent).toContain("Work"));
    expect(entryNames()).toEqual(["Work", "Personal"]);
    const unpin = container.querySelector("button[aria-label='Unpin Work as Main Entry']");
    expect(unpin?.getAttribute("aria-pressed")).toBe("true");
    expect(Array.from(container.querySelectorAll("span")).some((span) => span.textContent?.trim() === "Main")).toBe(true);
  });

  it("pins and unpins an Entry as the site's Main Entry", async () => {
    const asked: Request[] = [];
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal, work], fields }),
      "set-main": () => null,
    });
    sendMessage.mockImplementation(
      ((answer) => async (request: Request) => {
        asked.push(request);
        return answer(request);
      })(sendMessage.getMockImplementation()!),
    );

    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Work"));
    expect(container.querySelector("button[aria-pressed='true']")).toBeNull();

    const pin = container.querySelector<HTMLButtonElement>("button[aria-label='Pin Work as Main Entry']")!;
    await act(async () => pin.click());
    await vi.waitFor(() => expect(entryNames()).toEqual(["Work", "Personal"]));
    expect(asked).toContainEqual({ type: "set-main", tab: 1, uuid: "0022" });

    const unpin = container.querySelector<HTMLButtonElement>("button[aria-label='Unpin Work as Main Entry']")!;
    await act(async () => unpin.click());
    await vi.waitFor(() => expect(asked).toContainEqual({ type: "set-main", tab: 1, uuid: null }));
  });

  it("remembers the first-picked Entry as the Main Entry unless turned off", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
    });

    await openPopup();
    const toggle = await vi.waitFor(() => {
      const element = container.querySelector<HTMLButtonElement>("#auto-set-main");
      expect(element?.getAttribute("aria-checked")).toBe("true");
      return element!;
    });
    expect(container.textContent).toContain("Remember first-picked Entry as site default");

    await act(async () => toggle.click());

    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(stored.get("local:autoSetMainOnPick")).toBe(false);
  });

  it("adds a searched site to the Entry picked by default", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
    });

    await openPopup();

    await vi.waitFor(() =>
      expect(container.querySelector("#add-site")?.getAttribute("aria-checked")).toBe("true"),
    );
  });

  it("shows the Field icons in every field unless the user asks for them only on focus", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
    });

    await openPopup();
    const toggle = await vi.waitFor(() => {
      const element = container.querySelector<HTMLButtonElement>("#icons-on-focus");
      expect(element?.getAttribute("aria-checked")).toBe("false");
      return element!;
    });

    await act(async () => toggle.click());

    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(stored.get("local:fieldIconsOnFocus")).toBe(true);

    await act(async () => toggle.click());

    expect(stored.get("local:fieldIconsOnFocus")).toBe(false);
  });
});

describe("the popup following keefast", () => {
  /** The service worker telling the popup keefast's status changed. */
  async function statusChanged(status: Status) {
    const message: PopupMessage = { type: "status-changed", status };
    await act(async () => popupListeners.forEach((listener) => listener(message)));
  }

  /** The requests the popup sent, by type. */
  const asked = (type: Request["type"]) =>
    sendMessage.mock.calls.filter(([request]) => (request as Request).type === type);

  it("lists the page's Entries as soon as keefast unlocks, without Try again", async () => {
    let status: Status = "locked";
    answering({
      status: () => ({ status, unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("keefast is locked"));

    status = "paired";
    await statusChanged("paired");

    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));
  });

  it("says keefast is locked as soon as it locks", async () => {
    let status: Status = "paired";
    answering({
      status: () => ({ status, unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));

    status = "locked";
    await statusChanged("locked");

    await vi.waitFor(() => expect(container.textContent).toContain("keefast is locked"));
    expect(container.textContent).not.toContain("Personal");
  });

  it("asks nothing again for the status it already shows", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));

    await statusChanged("paired");

    expect(asked("status")).toHaveLength(1);
  });

  it("offers Open keefast while keefast is locked, and asks for it only when clicked", async () => {
    answering({
      status: () => ({ status: "locked", unpairedVault: false }),
      "open-app": () => null,
    });
    await openPopup();
    await vi.waitFor(() => expect(button("Open keefast")).toBeDefined());
    expect(button("Try again")).toBeDefined();
    expect(asked("open-app")).toHaveLength(0);

    await act(async () => button("Open keefast")!.click());

    expect(asked("open-app")).toHaveLength(1);
  });

  it("offers no Open keefast when keefast isn't running: the extension never starts it", async () => {
    answering({ status: () => ({ status: "not-running", unpairedVault: false }) });
    await openPopup();

    await vi.waitFor(() => expect(button("Try again")).toBeDefined());
    expect(button("Open keefast")).toBeUndefined();
  });

  it("locks keefast from Lock Vaults in its header, then says it is locked", async () => {
    let status: Status = "paired";
    answering({
      status: () => ({ status, unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
      lock: () => {
        status = "locked";
        return null;
      },
    });
    await openPopup();
    await vi.waitFor(() => expect(button("Lock Vaults")).toBeDefined());
    expect(asked("lock")).toHaveLength(0);

    await act(async () => button("Lock Vaults")!.click());
    expect(asked("lock")).toHaveLength(1);
    await statusChanged("locked");

    await vi.waitFor(() => expect(container.textContent).toContain("keefast is locked"));
    expect(button("Lock Vaults")).toBeUndefined();
  });

  it("offers no Lock Vaults until the browser is paired with an unlocked keefast", async () => {
    answering({ status: () => ({ status: "unpaired", unpairedVault: false }) });
    await openPopup();
    await vi.waitFor(() => expect(button("Pair")).toBeDefined());
    expect(button("Lock Vaults")).toBeUndefined();

    answering({ status: () => ({ status: "locked", unpairedVault: false }) });
    await statusChanged("locked");
    await vi.waitFor(() => expect(container.textContent).toContain("keefast is locked"));
    expect(button("Lock Vaults")).toBeUndefined();
  });
});

/** The requests the popup sent. */
const sent = () => sendMessage.mock.calls.map(([request]) => request as Request);

/** Types `text` into `input`, as the user would. */
async function typeInto(input: HTMLInputElement, text: string) {
  const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
  await act(async () => {
    setValue.call(input, text);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function searchBox(): HTMLInputElement {
  return container.querySelector<HTMLInputElement>("input[aria-label='Search keefast']")!;
}

function labelled(label: string): HTMLElement | null {
  return container.querySelector<HTMLElement>(`[aria-label='${label}']`);
}

const bank: FoundEntry = {
  uuid: "0033",
  name: "Bank",
  username: "carol",
  url: "https://bank.test",
  group: "Money / Banks",
  vault: "Personal",
  hasTotp: true,
};

describe("the popup's search", () => {
  it("searches keefast on a page it can't fill, listing where each Entry is, and no password", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => null,
      search: () => [bank],
      copy: () => true,
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("keefast can't fill this page."));
    expect(document.activeElement).toBe(searchBox());

    await typeInto(searchBox(), "bank");

    await vi.waitFor(() => expect(container.textContent).toContain("Bank"));
    expect(sent()).toContainEqual({ type: "search", tab: 1, query: "bank" });
    expect(container.textContent).toContain("https://bank.test");
    expect(container.textContent).toContain("Personal / Money / Banks");
    expect(container.textContent).toContain("TOTP");
    // Nothing to fill on this tab: the row fills nothing.
    expect(button("Bank")).toBeUndefined();

    await act(async () => labelled("Copy the password of Bank")!.click());

    expect(sent()).toContainEqual({
      type: "copy",
      tab: 1,
      uuid: "0033",
      field: "password",
      found: true,
    });
    await vi.waitFor(() => expect(container.textContent).toContain("keefast copied the password."));
    expect(container.textContent).toContain("clears it from the clipboard");
  });

  it("fills an Entry it found into a page with a sign-in form", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [], fields }),
      search: () => [bank],
      "fill-found": () => true,
    });
    const close = vi.spyOn(window, "close").mockImplementation(() => {});
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("No Entries for this site."));

    await typeInto(searchBox(), "bank");
    const row = await vi.waitFor(() => {
      const found = container.querySelector<HTMLButtonElement>("button[title='Fill it on this page']");
      expect(found).not.toBeNull();
      return found!;
    });
    await act(async () => row.click());

    expect(sent()).toContainEqual({ type: "fill-found", tab: 1, uuid: "0033" });
    await vi.waitFor(() => expect(close).toHaveBeenCalled());
    close.mockRestore();
  });

  it("says when nothing matches", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
      search: () => [],
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));

    await typeInto(searchBox(), "nothing");

    await vi.waitFor(() => expect(container.textContent).toContain("No Entries match."));
    expect(container.textContent).not.toContain("Passwords");
  });
});

describe("the popup's Entry rows", () => {
  const twoFactorEntry: EntrySummary = { ...work, uuid: "0033", name: "Bank", hasTotp: true };

  it("have keefast copy an Entry's username, password and TOTP code, one after another", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal, twoFactorEntry], fields }),
      copy: () => true,
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Bank"));
    // Personal has no TOTP: no button to copy a code.
    expect(labelled("Copy the TOTP code of Personal")).toBeNull();

    await act(async () => labelled("Copy the username of Bank")!.click());
    await act(async () => labelled("Copy the TOTP code of Bank")!.click());

    expect(sent()).toContainEqual({ type: "copy", tab: 1, uuid: "0033", field: "username" });
    expect(sent()).toContainEqual({ type: "copy", tab: 1, uuid: "0033", field: "totp" });
    await vi.waitFor(() => expect(container.textContent).toContain("keefast copied the TOTP code."));
  });

  it("say when keefast copied nothing", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
      copy: () => false,
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));

    await act(async () => labelled("Copy the password of Personal")!.click());

    await vi.waitFor(() => expect(container.textContent).toContain("Nothing was copied."));
  });

  it("show each Entry's Group, and its TOTP badge on a sign-in step before the 2FA step", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal, twoFactorEntry], fields }),
    });
    await openPopup();

    await vi.waitFor(() => expect(container.textContent).toContain("alice · Passwords"));
    expect(container.textContent).toContain("bob · Work");
    const badges = Array.from(container.querySelectorAll("span")).filter(
      (span) => span.textContent?.trim() === "TOTP",
    );
    expect(badges).toHaveLength(1);
  });

  it("move the focus with the arrow keys, from the search box down the rows and back", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal, work], fields }),
    });
    await openPopup();
    const rows = await vi.waitFor(() => {
      const found = Array.from(container.querySelectorAll<HTMLElement>("[data-row]"));
      expect(found).toHaveLength(2);
      return found;
    });
    expect(document.activeElement).toBe(rows[0]);
    const press = async (key: string) =>
      act(async () => {
        document.activeElement!.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
      });

    await press("ArrowDown");
    expect(document.activeElement).toBe(rows[1]);
    await press("ArrowDown");
    expect(document.activeElement).toBe(rows[1]);
    await press("ArrowUp");
    await press("ArrowUp");
    expect(document.activeElement).toBe(searchBox());
    await press("ArrowDown");
    expect(document.activeElement).toBe(rows[0]);
  });

  it("ask keefast again for the site's Entries from Refresh", async () => {
    let listed = [personal];
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: listed, fields }),
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));
    listed = [personal, work];

    await act(async () => labelled("Refresh")!.click());

    await vi.waitFor(() => expect(container.textContent).toContain("Work"));
    expect(sent()).toContainEqual({ type: "entries", tab: 1, refresh: true });
  });

  it("say a page with no sign-in form has nothing to fill, rather than blame a TOTP code", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({
        entries: [personal],
        fields: { login: false, totp: false, newPassword: false, payment: false },
      }),
      fill: () => false,
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));

    await act(async () => container.querySelector<HTMLButtonElement>("[data-row]")!.click());

    await vi.waitFor(() => expect(container.textContent).toContain("This page has no sign-in form."));
    expect(container.textContent).not.toContain("this Entry's code");
  });
});

describe("the popup's generator", () => {
  it("makes a password on a tab it can't fill, and has keefast copy it, with no Fill", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => null,
      generate: () => "G3nerated!",
      "copy-generated": () => true,
    });
    await openPopup();
    await vi.waitFor(() => expect(button("Generate password")).toBeDefined());

    await act(async () => button("Generate password")!.click());

    await vi.waitFor(() =>
      expect(container.querySelector<HTMLInputElement>("input[aria-label='Generated password']")?.value).toBe(
        "G3nerated!",
      ),
    );
    expect(button("Fill")).toBeUndefined();
    expect(container.textContent).not.toContain("This page has no new password field");

    await act(async () => button("Copy")!.click());

    expect(sent()).toContainEqual({ type: "copy-generated", password: "G3nerated!" });
    await vi.waitFor(() => expect(container.textContent).toContain("keefast copied the password."));
  });

  it("offers Fill and Copy on a sign-up page", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [], fields: { ...fields, newPassword: true } }),
      generate: () => "G3nerated!",
    });
    await openPopup();
    await vi.waitFor(() => expect(button("Generate password")).toBeDefined());

    await act(async () => button("Generate password")!.click());

    await vi.waitFor(() => expect(button("Fill")).toBeDefined());
    expect(button("Copy")).toBeDefined();
  });
});

describe("the popup's Cards", () => {
  const visa: FoundEntry = {
    uuid: "c0de",
    name: "Company Visa",
    username: "",
    url: "",
    group: "Cards",
    vault: "Personal",
    hasTotp: false,
  };
  const payment: PageFields = { login: false, totp: false, newPassword: false, payment: true };

  it("lists the Entries with a Card on a payment form, by name, and fills the one picked", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [], fields: payment }),
      cards: () => [visa],
      "fill-card": () => true,
    });
    const close = vi.spyOn(window, "close").mockImplementation(() => {});
    await openPopup();

    await vi.waitFor(() => expect(container.textContent).toContain("Company Visa"));
    expect(container.textContent).toContain("Fill a card");
    expect(sent()).toContainEqual({ type: "cards", tab: 1, query: "" });
    expect(sent().some(({ type }) => type === "fill-card")).toBe(false);

    await act(async () => button("Company VisaCards")!.click());

    expect(sent()).toContainEqual({ type: "fill-card", tab: 1, uuid: "c0de" });
    await vi.waitFor(() => expect(close).toHaveBeenCalled());
    close.mockRestore();
  });

  it("lists no Cards on a page without payment fields", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
      cards: () => [visa],
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));

    expect(container.textContent).not.toContain("Fill a card");
    expect(sent().some(({ type }) => type === "cards")).toBe(false);
  });
});

describe("the popup's settings", () => {
  it("lists every site keefast is hidden on, and shows it again on any of them", async () => {
    stored.set("local:hiddenSites", ["https://other.test", "https://example.com"]);
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
      "show-on-site": () => null,
    });
    await openPopup();
    await vi.waitFor(() => expect(container.textContent).toContain("Hidden on 2 sites"));
    expect(labelled("Show again on other.test")).not.toBeNull();
    expect(labelled("Show again on example.com")).not.toBeNull();

    await act(async () => labelled("Show again on other.test")!.click());

    await vi.waitFor(() => expect(stored.get("local:hiddenSites")).toEqual(["https://example.com"]));
    expect(sent().some(({ type }) => type === "show-on-site")).toBe(false);
    expect(labelled("Show again on other.test")).toBeNull();

    // The current tab's site: the service worker shows the icons in its page at once too.
    await act(async () => labelled("Show again on example.com")!.click());

    expect(sent()).toContainEqual({ type: "show-on-site", tab: 1 });
    expect(container.textContent).not.toContain("Hidden on");
  });

  it("copies the TOTP code after filling a login only once the user turns it on", async () => {
    answering({
      status: () => ({ status: "paired", unpairedVault: false }),
      entries: () => ({ entries: [personal], fields }),
    });
    await openPopup();
    const toggle = await vi.waitFor(() => {
      const element = container.querySelector<HTMLButtonElement>("#copy-totp");
      expect(element?.getAttribute("aria-checked")).toBe("false");
      return element!;
    });
    expect(container.textContent).toContain("Copy the TOTP code after filling a login");

    await act(async () => toggle.click());

    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect(stored.get("local:copyTotpOnFill")).toBe(true);
  });
});
