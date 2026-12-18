import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { STATUS_COLOR, STATUS_LOOKS, type ToolbarAction, showCopied, showStatus } from "../src/badge";
import type { Status } from "../src/keefast";

/**
 * The toolbar button as the browser draws it: a tab's own text and colour, where set, over those
 * of every tab.
 */
class FakeToolbar implements ToolbarAction {
  text = new Map<number | undefined, string>();
  color = new Map<number | undefined, string>();
  title = new Map<number | undefined, string>();
  async setBadgeText({ text, tabId }: { text?: string; tabId?: number }) {
    if (text === null || text === undefined) this.text.delete(tabId);
    else this.text.set(tabId, text);
  }
  async setBadgeBackgroundColor({ color, tabId }: { color: string; tabId?: number }) {
    this.color.set(tabId, color);
  }
  async setTitle({ title, tabId }: { title: string; tabId?: number }) {
    this.title.set(tabId, title);
  }
  /** What the button shows in `tab`. */
  shown(tab: number) {
    return {
      text: this.text.get(tab) ?? this.text.get(undefined),
      color: this.color.get(tab) ?? this.color.get(undefined),
      title: this.title.get(tab) ?? this.title.get(undefined),
    };
  }
}

let toolbar: FakeToolbar;

beforeEach(() => {
  toolbar = new FakeToolbar();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("the status badge", () => {
  it.each<[Status, string]>([
    ["paired", ""],
    ["unpaired", "!"],
    ["locked", "lock"],
    ["not-running", "off"],
  ])("shows %s the same in every tab", async (status, text) => {
    await showStatus(toolbar, status);

    expect(toolbar.shown(1)).toEqual({ text, color: STATUS_COLOR, title: STATUS_LOOKS[status].title });
    expect(toolbar.shown(2)).toEqual(toolbar.shown(1));
    expect([...toolbar.text.keys()]).toEqual([undefined]);
  });

  it("says nothing about any site", () => {
    for (const { text, title } of Object.values(STATUS_LOOKS)) {
      expect(`${text} ${title}`).not.toMatch(/https?:|\.com|\.test/);
    }
  });
});

describe("a copy's result beside the status", () => {
  it("shows in its tab for a moment, then the status as it is by then", async () => {
    vi.useFakeTimers();
    await showStatus(toolbar, "paired");

    await showCopied(toolbar, 1, true, 2000);
    expect(toolbar.shown(1)).toMatchObject({ text: "✓", color: "#15803d" });
    expect(toolbar.shown(2)).toMatchObject({ text: "" });

    // keefast locks meanwhile: the copy's result stays for its moment, in its tab.
    await showStatus(toolbar, "locked");
    expect(toolbar.shown(1).text).toBe("✓");
    expect(toolbar.shown(2).text).toBe("lock");

    await vi.advanceTimersByTimeAsync(2000);
    expect(toolbar.shown(1)).toEqual(toolbar.shown(2));
    expect(toolbar.shown(1)).toMatchObject({ text: "lock", color: STATUS_COLOR });
  });

  it("shows a copy that failed, then the status", async () => {
    vi.useFakeTimers();
    await showStatus(toolbar, "unpaired");

    await showCopied(toolbar, 1, false, 2000);
    expect(toolbar.shown(1)).toMatchObject({ text: "✕", color: "#b91c1c" });

    await vi.advanceTimersByTimeAsync(2000);
    expect(toolbar.shown(1)).toMatchObject({ text: "!", color: STATUS_COLOR });
  });
});
