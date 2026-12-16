// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PaletteMessage, PaletteStart } from "../src/messages";

const sendMessage = vi.fn();

vi.mock("wxt/browser", () => ({ browser: { runtime: { sendMessage } } }));

// React tells apart tests that wait for its updates with act().
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const { Palette } = await import("../src/entrypoints/palette/Palette");

const start: PaletteStart = { mode: "generate", site: "example.com", entries: [] };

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

function button(label: string): HTMLButtonElement | undefined {
  return Array.from(container.querySelectorAll("button")).find(
    (button) => button.textContent?.trim() === label,
  );
}

describe("the palette's generator", () => {
  it("has Fill focused, and enabled, as soon as a password is made", async () => {
    sendMessage.mockImplementation(async ({ request }: PaletteMessage) => {
      switch (request.type) {
        case "open":
          return { ok: true, value: start };
        case "generate":
          return { ok: true, value: "G3nerated!" };
        default:
          return { ok: true, value: null };
      }
    });

    await act(async () => root.render(<Palette />));

    await vi.waitFor(() => expect(button("Fill")?.disabled).toBe(false));
    // Enter fills only when the focused Fill button is enabled by then.
    expect(document.activeElement).toBe(button("Fill"));
  });

  it("focuses Fill again for another password", async () => {
    let made = 0;
    sendMessage.mockImplementation(async ({ request }: PaletteMessage) => {
      switch (request.type) {
        case "open":
          return { ok: true, value: start };
        case "generate":
          made += 1;
          return { ok: true, value: `G3nerated-${made}` };
        default:
          return { ok: true, value: null };
      }
    });
    await act(async () => root.render(<Palette />));
    await vi.waitFor(() => expect(made).toBe(1));

    await act(async () => button("Another")!.click());

    await vi.waitFor(() => expect(made).toBe(2));
    expect(document.activeElement).toBe(button("Fill"));
  });
});

describe("the palette's Main Entry", () => {
  beforeEach(() => {
    // The Entries' list measures itself and scrolls its selected item into view: jsdom does neither.
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    Element.prototype.scrollIntoView ??= () => {};
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const personal = { uuid: "0011", name: "Personal", username: "alice", hasTotp: false, group: "Passwords" };
  const work = { uuid: "0022", name: "Work", username: "bob", hasTotp: false, group: "Work" };

  function pinLabels(): string[] {
    return Array.from(container.querySelectorAll("button[aria-label$=' as Main Entry']")).map(
      (button) => button.getAttribute("aria-label")!,
    );
  }

  function answering(entriesStart: PaletteStart, asked: PaletteMessage["request"][]) {
    sendMessage.mockImplementation(async ({ request }: PaletteMessage) => {
      asked.push(request);
      return request.type === "open" ? { ok: true, value: entriesStart } : { ok: true, value: null };
    });
  }

  it("lists the site's Main Entry first, with a Main badge", async () => {
    answering({ mode: "entries", site: "example.com", entries: [personal, work], mainEntry: "0022" }, []);

    await act(async () => root.render(<Palette />));

    await vi.waitFor(() =>
      expect(pinLabels()).toEqual(["Unpin Work as Main Entry", "Pin Personal as Main Entry"]),
    );
    expect(Array.from(container.querySelectorAll("span")).some((span) => span.textContent?.trim() === "Main")).toBe(true);
  });

  it("pins and unpins an Entry as the site's Main Entry", async () => {
    const asked: PaletteMessage["request"][] = [];
    answering({ mode: "entries", site: "example.com", entries: [personal, work] }, asked);
    await act(async () => root.render(<Palette />));
    await vi.waitFor(() =>
      expect(pinLabels()).toEqual(["Pin Personal as Main Entry", "Pin Work as Main Entry"]),
    );

    const pin = container.querySelector<HTMLButtonElement>("button[aria-label='Pin Work as Main Entry']")!;
    await act(async () => pin.click());

    await vi.waitFor(() =>
      expect(pinLabels()).toEqual(["Unpin Work as Main Entry", "Pin Personal as Main Entry"]),
    );
    expect(asked).toContainEqual({ type: "set-main", uuid: "0022" });

    const unpin = container.querySelector<HTMLButtonElement>("button[aria-label='Unpin Work as Main Entry']")!;
    await act(async () => unpin.click());

    await vi.waitFor(() => expect(asked).toContainEqual({ type: "set-main", uuid: null }));
    expect(pinLabels()).toEqual(["Pin Personal as Main Entry", "Pin Work as Main Entry"]);
  });
});

describe("the palette's Entries, modes and copies", () => {
  beforeEach(() => {
    vi.stubGlobal(
      "ResizeObserver",
      class {
        observe() {}
        unobserve() {}
        disconnect() {}
      },
    );
    Element.prototype.scrollIntoView ??= () => {};
  });
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const personal = { uuid: "0011", name: "Personal", username: "alice", hasTotp: false, group: "Passwords" };
  const bank = {
    uuid: "0033",
    name: "Bank",
    username: "carol",
    url: "https://bank.test/login",
    group: "Money / Banks",
    vault: "Personal Vault",
    hasTotp: true,
  };
  const visa = { ...bank, uuid: "c0de", name: "Company Visa", username: "", url: "", hasTotp: false };

  /** Answers the palette's requests as the service worker would, recording them. */
  function answering(asked: PaletteMessage["request"][]) {
    sendMessage.mockImplementation(async ({ request }: PaletteMessage) => {
      asked.push(request);
      switch (request.type) {
        case "open":
          return { ok: true, value: { mode: "entries", site: "example.com", entries: [personal] } };
        case "switch":
          return { ok: true, value: { mode: request.mode, site: "example.com", entries: [] } };
        case "search":
          return { ok: true, value: [bank] };
        case "cards":
          return { ok: true, value: [visa] };
        case "generate":
          return { ok: true, value: "G3nerated!" };
        case "copy-generated":
          return { ok: true, value: true };
        default:
          return { ok: true, value: false };
      }
    });
  }

  async function typeInto(input: HTMLInputElement, text: string) {
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    await act(async () => {
      setValue.call(input, text);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
  }

  const labelled = (label: string) =>
    container.querySelector<HTMLButtonElement>(`button[aria-label='${label}']`);

  it("shows the URL, Vault and Group of the Entries the search found", async () => {
    answering([]);
    await act(async () => root.render(<Palette />));
    await vi.waitFor(() => expect(container.textContent).toContain("Personal"));

    await typeInto(container.querySelector("input")!, "bank");

    await vi.waitFor(() => expect(container.textContent).toContain("https://bank.test/login"));
    expect(container.textContent).toContain("Personal Vault / Money / Banks");
  });

  it("fills only one field of an Entry, or has keefast copy one, without filling it all", async () => {
    const asked: PaletteMessage["request"][] = [];
    answering(asked);
    await act(async () => root.render(<Palette />));
    await vi.waitFor(() => expect(labelled("Fill only the username of Personal")).not.toBeNull());
    // Personal has no TOTP.
    expect(labelled("Fill only the TOTP code of Personal")).toBeNull();

    await act(async () => labelled("Fill only the username of Personal")!.click());
    await act(async () => labelled("Copy the password of Personal")!.click());
    await typeInto(container.querySelector("input")!, "bank");
    await vi.waitFor(() => expect(labelled("Copy the TOTP code of Bank")).not.toBeNull());
    await act(async () => labelled("Copy the TOTP code of Bank")!.click());
    await act(async () => labelled("Fill only the TOTP code of Bank")!.click());

    expect(asked).toContainEqual({ type: "fill", uuid: "0011", found: false, part: "username" });
    expect(asked).toContainEqual({ type: "copy", uuid: "0011", found: false, field: "password" });
    expect(asked).toContainEqual({ type: "copy", uuid: "0033", found: true, field: "totp" });
    expect(asked).toContainEqual({ type: "fill", uuid: "0033", found: true, part: "totp" });
    // No whole-Entry fill: the buttons don't select their item.
    expect(asked.filter((request) => request.type === "fill" && !("part" in request))).toEqual([]);
  });

  it("switches between Entries, a new password and Cards", async () => {
    const asked: PaletteMessage["request"][] = [];
    answering(asked);
    await act(async () => root.render(<Palette />));
    const tab = (name: string) =>
      Array.from(container.querySelectorAll<HTMLButtonElement>("[role='tab']")).find(
        (button) => button.textContent === name,
      )!;
    await vi.waitFor(() => expect(tab("Entries").getAttribute("aria-selected")).toBe("true"));

    await act(async () => tab("New password").click());

    await vi.waitFor(() =>
      expect(container.querySelector<HTMLInputElement>("input[aria-label='Generated password']")?.value).toBe(
        "G3nerated!",
      ),
    );
    expect(asked).toContainEqual({ type: "switch", mode: "generate" });
    expect(tab("New password").getAttribute("aria-selected")).toBe("true");

    await act(async () => tab("Cards").click());

    await vi.waitFor(() => expect(container.textContent).toContain("Company Visa"));
    expect(asked).toContainEqual({ type: "switch", mode: "payment" });

    await act(async () => tab("Entries").click());
    expect(asked).toContainEqual({ type: "switch", mode: "entries" });
  });

  it("has keefast copy the password it generated", async () => {
    const asked: PaletteMessage["request"][] = [];
    sendMessage.mockImplementation(async ({ request }: PaletteMessage) => {
      asked.push(request);
      if (request.type === "open") return { ok: true, value: start };
      if (request.type === "generate") return { ok: true, value: "G3nerated!" };
      return { ok: true, value: true };
    });
    await act(async () => root.render(<Palette />));
    await vi.waitFor(() => expect(button("Copy")?.disabled).toBe(false));

    await act(async () => button("Copy")!.click());

    expect(asked).toContainEqual({ type: "copy-generated", password: "G3nerated!" });
    await vi.waitFor(() => expect(container.textContent).toContain("keefast copied the password."));
  });
});

describe("the palette generator's overrides", () => {
  it("asks for a password of the length and symbols the user chose, keeping their focus", async () => {
    const asked: PaletteMessage["request"][] = [];
    sendMessage.mockImplementation(async ({ request }: PaletteMessage) => {
      asked.push(request);
      if (request.type === "open") return { ok: true, value: start };
      if (request.type === "generate") return { ok: true, value: `made-${asked.length}` };
      return { ok: true, value: null };
    });
    await act(async () => root.render(<Palette />));
    await vi.waitFor(() => expect(asked).toContainEqual({ type: "generate" }));
    const length = container.querySelector<HTMLInputElement>("input[aria-label='Length']")!;
    const symbols = container.querySelector<HTMLSelectElement>("select[aria-label='Symbols']")!;

    await act(async () => length.focus());
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;
    await act(async () => {
      setValue.call(length, "12");
      length.dispatchEvent(new Event("input", { bubbles: true }));
    });

    await vi.waitFor(() => expect(asked).toContainEqual({ type: "generate", length: 12 }));
    expect(document.activeElement).toBe(length);

    await act(async () => {
      symbols.value = "without";
      symbols.dispatchEvent(new Event("change", { bubbles: true }));
    });

    await vi.waitFor(() =>
      expect(asked).toContainEqual({ type: "generate", length: 12, symbols: false }),
    );
  });

  it("says when keefast can't make a password of that length", async () => {
    sendMessage.mockImplementation(async ({ request }: PaletteMessage) => {
      if (request.type === "open") return { ok: true, value: start };
      if (request.type === "generate") {
        return "length" in request
          ? { ok: false, reason: "denied" }
          : { ok: true, value: "G3nerated!" };
      }
      return { ok: true, value: null };
    });
    await act(async () => root.render(<Palette />));
    const length = await vi.waitFor(() => {
      const input = container.querySelector<HTMLInputElement>("input[aria-label='Length']");
      expect(input).not.toBeNull();
      return input!;
    });
    const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!;

    await act(async () => {
      setValue.call(length, "9999");
      length.dispatchEvent(new Event("input", { bubbles: true }));
    });

    await vi.waitFor(() =>
      expect(container.textContent).toContain("keefast can't make a password like that."),
    );
    expect(button("Fill")?.disabled).toBe(true);
  });
});
