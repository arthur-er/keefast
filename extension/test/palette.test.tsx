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
