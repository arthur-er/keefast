// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { TabMessage } from "../src/messages";

const listeners: ((message: TabMessage) => void)[] = [];
vi.mock("wxt/browser", () => ({
  browser: {
    runtime: {
      getURL: (path: string) => `chrome-extension://ext-id${path}`,
      onMessage: { addListener: (listener: (message: TabMessage) => void) => listeners.push(listener) },
    },
  },
}));

const { hostPalette } = await import("../src/palette-host");

/** The palette's frame, from the closed shadow root it is in, as the browser would see it. */
let shadows: ShadowRoot[];

beforeEach(() => {
  document.documentElement.innerHTML = "<head></head><body></body>";
  shadows = [];
  const attach = Element.prototype.attachShadow;
  vi.spyOn(Element.prototype, "attachShadow").mockImplementation(function (this: Element, init) {
    const root = attach.call(this, init);
    shadows.push(root);
    return root;
  });
});

describe("the Command palette's frame", () => {
  it("follows the system's colour scheme, as the palette does, whatever the page's is", () => {
    document.head.innerHTML = `<meta name="color-scheme" content="dark">`;
    hostPalette();

    for (const listener of listeners) {
      listener({ type: "open-palette", url: "chrome-extension://ext-id/palette.html#token" });
    }

    const frame = shadows.at(-1)!.querySelector("iframe")!;
    expect(frame.getAttribute("style")).toContain("color-scheme: light dark");
    const css = readFileSync("src/entrypoints/palette/palette.css", "utf8");
    expect(css).toMatch(/html,\s*body\s*\{[^}]*color-scheme: light dark;/);
  });

  it("opens only the extension's own palette", () => {
    hostPalette();

    for (const listener of listeners) {
      listener({ type: "open-palette", url: "https://evil.example/palette.html" });
    }

    expect(document.querySelector("keefast-palette")).toBeNull();
  });
});
