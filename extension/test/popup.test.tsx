// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EntrySummary } from "../src/companion";
import type { PageFields } from "../src/forms";
import type { Status } from "../src/keefast";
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
