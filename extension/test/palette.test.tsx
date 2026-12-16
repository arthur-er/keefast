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
