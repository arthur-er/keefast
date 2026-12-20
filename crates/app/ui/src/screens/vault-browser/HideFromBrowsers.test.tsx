import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { EntryDetail } from "@/bindings";

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  api: { setHiddenFromBrowser: vi.fn(async () => null) },
}));

const { HideFromBrowsers } = await import("./HideFromBrowsers");
const { api } = await import("@/api");

afterEach(cleanup);

const entry = (hiddenFromBrowser: boolean, { groupHidingFromBrowser = null as string | null, inRecycleBin = false } = {}) =>
  ({ vault: 1, id: "e1", hiddenFromBrowser, groupHidingFromBrowser, inRecycleBin }) as EntryDetail;

/** What a screen reader says after the switch's name: the text its `aria-describedby` names. */
const description = (element: HTMLElement) => document.getElementById(element.getAttribute("aria-describedby") ?? "")?.textContent;

describe("Hide from browsers", () => {
  it("hides an offered Entry from browsers, and offers a hidden one again", () => {
    const { rerender } = render(<HideFromBrowsers entry={entry(false)} />);
    const toggle = screen.getByRole("switch", { name: "Hide from browsers" });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle);
    expect(api.setHiddenFromBrowser).toHaveBeenLastCalledWith(1, "e1", true);

    rerender(<HideFromBrowsers entry={entry(true)} />);
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    fireEvent.click(toggle);
    expect(api.setHiddenFromBrowser).toHaveBeenLastCalledWith(1, "e1", false);
  });

  it("shows an Entry its Group hides as hidden, naming the Group, and can't offer it again", () => {
    vi.mocked(api.setHiddenFromBrowser).mockClear();
    render(<HideFromBrowsers entry={entry(false, { groupHidingFromBrowser: "Finance" })} />);
    const toggle = screen.getByRole("switch", { name: "Hide from browsers" });
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect((toggle as HTMLButtonElement).disabled).toBe(true);
    expect(description(toggle)).toBe("Hidden by its Group Finance: the Companion extension never offers its Entries to a site.");
    fireEvent.click(toggle);
    expect(api.setHiddenFromBrowser).not.toHaveBeenCalled();
  });

  it("shows an Entry in the Recycle Bin as hidden, as browsers are never offered it", () => {
    vi.mocked(api.setHiddenFromBrowser).mockClear();
    render(<HideFromBrowsers entry={entry(false, { inRecycleBin: true })} />);
    const toggle = screen.getByRole("switch", { name: "Hide from browsers" });
    expect(toggle.getAttribute("aria-checked")).toBe("true");
    expect((toggle as HTMLButtonElement).disabled).toBe(true);
    expect(description(toggle)).toBe("In the Recycle Bin: the Companion extension never offers it to a site.");
    fireEvent.click(toggle);
    expect(api.setHiddenFromBrowser).not.toHaveBeenCalled();
  });

  it("says nothing of a Group for an Entry hidden by its own mark", () => {
    render(<HideFromBrowsers entry={entry(true)} />);
    const toggle = screen.getByRole("switch", { name: "Hide from browsers" });
    expect((toggle as HTMLButtonElement).disabled).toBe(false);
    expect(description(toggle)).toBe("The Companion extension never offers this Entry to a site.");
  });
});
