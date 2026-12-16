// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EntrySummary } from "../src/companion";
import type { PageFields } from "../src/forms";
import type { Answer, Answers, Request } from "../src/messages";

/** What the service worker answers the popup, by request. */
type Answering = { [T in Request["type"]]?: () => Answers[T] };

const sendMessage = vi.fn();

vi.mock("wxt/browser", () => ({
  browser: {
    runtime: { sendMessage },
    tabs: { query: async () => [{ id: 1, url: "https://example.com/login" }] },
    permissions: { contains: async () => false },
  },
}));

vi.mock("wxt/utils/storage", () => ({
  storage: {
    defineItem: <T,>(_key: string, { fallback }: { fallback: T }) => ({
      getValue: async () => fallback,
      setValue: async () => {},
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
