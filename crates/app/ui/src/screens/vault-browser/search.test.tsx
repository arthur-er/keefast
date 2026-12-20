import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import type { Api } from "@/api";

// The whole app over the mock backend: searching the Entry list, with what matched marked and
// operators, the row copy buttons and the sort (#208). Each test loads the app afresh, so it
// starts from the mock's fake Vaults with Personal shown and GitHub selected.

beforeAll(() => {
  window.matchMedia ??= ((query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  })) as typeof window.matchMedia;
  Element.prototype.scrollIntoView ??= () => {};
});

afterEach(async () => {
  const { dismissToast } = await import("@/kit/Toast");
  act(() => dismissToast());
  cleanup();
});

const SLOW = { timeout: 30_000 };
const WAIT = { timeout: 10_000 };

async function app(prepare?: (api: Api) => Promise<unknown>) {
  vi.resetModules();
  const { createQueryClient } = await import("@/api/queries");
  const { App } = await import("@/App");
  const { TooltipProvider } = await import("@/kit");
  const { api } = await import("@/api");
  await prepare?.(api);
  render(
    <QueryClientProvider client={createQueryClient()}>
      <TooltipProvider>
        <App />
      </TooltipProvider>
    </QueryClientProvider>,
  );
  await screen.findByRole("heading", { name: "GitHub" }, WAIT);
  await waitFor(() => expect(titles()).toContain("GitHub"), WAIT);
  return api;
}

const entryList = () => screen.getByRole("region", { name: "Entries" });
const rows = () => [...entryList().querySelectorAll<HTMLElement>("[role=listitem]")];
const headings = () => entryList().querySelectorAll(".C-ghead").length;
const titles = () => rows().map((row) => row.querySelector(".t")?.textContent ?? "");
const row = (title: string) => rows().find((row) => row.querySelector(".t")?.textContent === title)!;
const marked = (element: Element) => [...element.querySelectorAll("mark")].map((mark) => mark.textContent).join("|");
const searchField = () => screen.getByRole("textbox", { name: "Search Entries" });

async function search(text: string) {
  fireEvent.change(searchField(), { target: { value: text } });
}

describe("searching the Entry list", SLOW, () => {
  it("marks what matched in the title and username, says how many match, and × clears it", async () => {
    await app();
    await search("hub");
    await waitFor(() => expect(titles()).toEqual(["GitHub"]), WAIT);
    expect(marked(row("GitHub").querySelector(".t")!)).toBe("Hub");
    expect(screen.getByText("1 match")).toBeTruthy();

    await search("arthur-er");
    await waitFor(() => expect(titles()).toEqual(["GitHub", "Proton Mail", "Spotify"]), WAIT);
    expect(marked(row("Spotify").querySelector(".u")!)).toBe("arthur-er");
    expect(screen.getByText("3 matches")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Clear search" }));
    expect((searchField() as HTMLInputElement).value).toBe("");
    await waitFor(() => expect(titles().length).toBeGreaterThan(5), WAIT);
  });

  it("keeps the marks on rows selected together", async () => {
    await app();
    await search("o");
    // The list keeps the last results, Google among them, until the search's come: only the count
    // says they have (#265).
    await screen.findByText(/^\d+ match(es)?$/, undefined, WAIT);
    fireEvent.mouseDown(row("Google"), { button: 0 });
    fireEvent.mouseDown(row("Proton Mail"), { button: 0, ctrlKey: true });
    await screen.findByRole("toolbar", { name: "Selected Entries" }, WAIT);

    expect(row("Google").getAttribute("aria-selected")).toBe("true");
    expect(row("Proton Mail").getAttribute("aria-selected")).toBe("true");
    expect(marked(row("Google").querySelector(".t")!)).toBe("o");
    expect(marked(row("Proton Mail").querySelector(".t")!)).toBe("o");
  });

  it("takes tag:, url:, has: and - operators, and names where a word was found off the row", async () => {
    await app();
    await search("tag:email");
    await waitFor(() => expect(titles().sort()).toEqual(["Fastmail", "Google", "Proton Mail"]), WAIT);

    await search("tag:email -tag:2fa");
    await waitFor(() => expect(titles().sort()).toEqual(["Fastmail", "Google"]), WAIT);

    await search("has:totp tag:email");
    await waitFor(() => expect(titles()).toEqual(["Proton Mail"]), WAIT);

    await search("gist");
    await waitFor(() => expect(titles()).toEqual(["GitHub"]), WAIT);
    expect(within(row("GitHub")).getByLabelText("Found in Other URL")).toBeTruthy();

    // The cue names the place only, never what it holds.
    await search("settings");
    await waitFor(() => expect(within(row("GitHub")).getByLabelText("Found in Notes")).toBeTruthy(), WAIT);
    expect(titles()).toEqual(["GitHub"]);
    expect(row("GitHub").textContent).not.toContain("settings");
  });

  it("says what it searches, and offers every Vault when the shown one has no match", async () => {
    await app();
    expect(searchField().getAttribute("placeholder")).toBe("Search Personal");
    await search("AWS");
    fireEvent.click(await screen.findByRole("button", { name: "Search across all Vaults" }, WAIT));

    await waitFor(() => expect(titles()).toEqual(["AWS root"]), WAIT);
    expect(searchField().getAttribute("placeholder")).toBe("Search all Vaults");
    expect((searchField() as HTMLInputElement).value).toBe("AWS");
  });
});

describe("a row's copy buttons", SLOW, () => {
  it("copy through keefast's clipboard without selecting or dragging the row", async () => {
    const api = await app();
    const copyField = vi.spyOn(api, "copyField");
    const button = within(row("Netflix")).getByRole("button", { name: "Copy password of Netflix" });

    const moveEntries = vi.spyOn(api, "moveEntries");
    // A press that moves on a copy button doesn't drag the row, even over a Group.
    document.elementFromPoint = () => screen.getByRole("button", { name: /^Finance/ });
    fireEvent.pointerDown(button, { pointerId: 1, button: 0, clientX: 10, clientY: 10 });
    fireEvent.mouseDown(button, { button: 0 });
    fireEvent.pointerMove(button, { pointerId: 1, button: 0, clientX: 60, clientY: 90 });
    fireEvent.pointerUp(button, { pointerId: 1, button: 0, clientX: 60, clientY: 90 });
    fireEvent.click(button);
    await waitFor(() => expect(copyField).toHaveBeenCalledWith(0, "e8", { kind: "password" }), WAIT);
    expect(screen.getByRole("heading", { name: "GitHub" })).toBeTruthy();
    expect(row("Netflix").getAttribute("aria-current")).toBeNull();
    expect(moveEntries).not.toHaveBeenCalled();
  });
});

describe("sorting the Entry list", SLOW, () => {
  it("goes the other way round and flat, and remembers it for the next start", async () => {
    const api = await app();
    const save = vi.spyOn(api, "setEntryListOrder");
    const before = titles();
    expect(headings()).toBeGreaterThan(0);

    const menu = async (item: RegExp) => {
      fireEvent.pointerDown(screen.getByRole("button", { name: "Sort Entries" }), { button: 0, ctrlKey: false, pointerType: "mouse" });
      fireEvent.click(await screen.findByRole("menuitem", { name: item }, WAIT));
    };
    await menu(/Under Group headings/);
    await waitFor(() => expect(headings()).toBe(0), WAIT);
    const flat = titles();
    expect(flat).toEqual([...flat].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base" })));

    await menu(/Z to A/);
    await waitFor(() => expect(titles()).toEqual([...flat].reverse()), WAIT);
    expect(before).not.toEqual(titles());
    await waitFor(() => expect(save).toHaveBeenLastCalledWith({ sort: "title", reversed: true, grouped: false }), WAIT);
    expect((await api.getSettings()).entryList).toEqual({ sort: "title", reversed: true, grouped: false });
  });

  it("starts in the order last chosen", async () => {
    await app((api) => api.setEntryListOrder({ sort: "title", reversed: true, grouped: false }));
    // The saved order ungroups the list at once, but its rows stay in the first order until the
    // Entries come back in the saved one: wait for those (#265).
    await waitFor(() => {
      expect(headings()).toBe(0);
      const shown = titles();
      expect(shown).toEqual([...shown].sort((a, b) => b.localeCompare(a, undefined, { sensitivity: "base" })));
    }, WAIT);
  });
});
