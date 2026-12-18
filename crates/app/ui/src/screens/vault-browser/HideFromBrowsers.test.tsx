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

const entry = (hiddenFromBrowser: boolean) => ({ vault: 1, id: "e1", hiddenFromBrowser }) as EntryDetail;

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
});
