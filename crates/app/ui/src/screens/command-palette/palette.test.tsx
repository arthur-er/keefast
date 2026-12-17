import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The whole app over the mock backend: the command palette's Password Generator, its places to
// go to, Recent, "N more matches", the Entry keys, and key caps that follow the keys the user
// gave a shortcut (#208). Each test loads the app afresh, so it starts from the mock's fake
// Vaults with GitHub selected.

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
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(async () => {
  const { dismissToast } = await import("@/kit/Toast");
  act(() => dismissToast());
  cleanup();
});

const SLOW = { timeout: 30_000 };
const WAIT = { timeout: 10_000 };

async function app() {
  vi.resetModules();
  const { createQueryClient } = await import("@/api/queries");
  const { App } = await import("@/App");
  const { TooltipProvider } = await import("@/kit");
  const { api } = await import("@/api");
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
const titles = () => rows().map((row) => row.querySelector(".t")?.textContent ?? "");
const searchField = () => screen.getByRole("textbox", { name: "Search Entries" });
const crumbs = () => screen.getByRole("navigation", { name: "Breadcrumbs" });
const query = () => document.querySelector<HTMLInputElement>("[cmdk-input]")!;
const options = () => screen.queryAllByRole("option").map((option) => option.querySelector(".lbl")?.textContent ?? option.textContent);

/** Opens the palette with Ctrl K and types `text`. */
async function palette(text = "") {
  fireEvent.keyDown(window, { key: "k", ctrlKey: true });
  await waitFor(() => expect(query()).toBeTruthy(), WAIT);
  if (text) fireEvent.change(query(), { target: { value: text } });
}

/** The option labelled `label`, once it shows: matched words are marked, so its accessible name
 * runs them together. */
async function option(label: string | RegExp): Promise<HTMLElement> {
  let found: HTMLElement | undefined;
  await waitFor(() => {
    found = screen.queryAllByRole("option").find((option) => {
      const text = option.querySelector(".lbl")?.textContent ?? "";
      return typeof label === "string" ? text === label : label.test(text);
    });
    expect(found).toBeTruthy();
  }, WAIT);
  return found!;
}

/** The palette's section headed `heading`, by its options' labels. */
function section(heading: string): string[] {
  const group = [...document.querySelectorAll("[cmdk-group]")].find((group) => group.querySelector("[cmdk-group-heading]")?.textContent === heading);
  return group ? [...group.querySelectorAll("[role=option]")].map((option) => option.querySelector(".lbl")?.textContent ?? "") : [];
}


describe("the Password Generator", SLOW, () => {
  it("opens from the palette and the toolbar, and copies the password as a secret", async () => {
    const api = await app();
    const copy = vi.spyOn(api, "copyText");
    await palette("password generator");
    fireEvent.click(await option("Password Generator"));
    const dialog = await screen.findByRole("dialog", { name: "Password Generator" }, WAIT);
    // The button waits for the generator's first password.
    const copyPassword = within(dialog).getByRole("button", { name: /Copy password/ });
    await waitFor(() => expect(copyPassword.hasAttribute("disabled")).toBe(false), WAIT);
    fireEvent.click(copyPassword);
    await waitFor(() => expect(copy).toHaveBeenCalledWith(expect.any(String), true), WAIT);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Password Generator" })).toBeNull(), WAIT);

    fireEvent.click(screen.getByRole("button", { name: "Password Generator" }));
    expect(await screen.findByRole("dialog", { name: "Password Generator" }, WAIT)).toBeTruthy();
  });
});

describe("going places from the palette", SLOW, () => {
  it("goes to a Group, and lists every place on Go to…", async () => {
    await app();
    await palette("email");
    await waitFor(() => expect(section("Go to")).toContain("Personal / Email"), WAIT);
    fireEvent.click(await option("Personal / Email"));
    await waitFor(() => expect(within(crumbs()).getByText("Email")).toBeTruthy(), WAIT);

    await palette();
    fireEvent.click(await option("Go to…"));
    await waitFor(() => expect(options()).toEqual(expect.arrayContaining(["Personal", "Work", "With TOTP", "Recycle Bin", "Tag dev", "Red Entries"])), WAIT);
    fireEvent.change(query(), { target: { value: "red" } });
    fireEvent.click(await option("Red Entries"));
    await waitFor(() => expect(searchField().getAttribute("placeholder")).toBe("Search red Entries"), WAIT);
  });

  it("leaves Next, Previous, First and Last Entry out until searched for", async () => {
    await app();
    await palette();
    await waitFor(() => expect(options().length).toBeGreaterThan(3), WAIT);
    expect(options()).not.toEqual(expect.arrayContaining(["Next Entry"]));
    expect(options().some((label) => /^(Next|Previous|First|Last) Entry$/.test(label ?? ""))).toBe(false);
    fireEvent.change(query(), { target: { value: "next entry" } });
    expect(await option("Next Entry")).toBeTruthy();
  });

  it("lists what it ran lately first, while nothing is typed", async () => {
    await app();
    await palette("password generator");
    fireEvent.click(await option("Password Generator"));
    fireEvent.keyDown(await screen.findByRole("dialog", { name: "Password Generator" }, WAIT), { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Password Generator" })).toBeNull(), WAIT);

    await palette();
    await waitFor(() => expect(section("Recent")).toEqual(["Password Generator"]), WAIT);
  });

  it("lists a place gone to under Recent, typed for or picked from Go to…", async () => {
    await app();
    await palette("red entries");
    fireEvent.click(await option("Red Entries"));
    await waitFor(() => expect(query()).toBeNull(), WAIT);

    await palette();
    await waitFor(() => expect(section("Recent")).toEqual(["Red Entries"]), WAIT);
  });

  it("lists an Entry it ran under Recent as it is now, and not once it is in the Recycle Bin", async () => {
    const api = await app();
    await palette("netflix");
    fireEvent.click(await option("Netflix"));
    fireEvent.keyDown(query(), { key: "Escape" });
    fireEvent.keyDown(query() ?? window, { key: "Escape" });
    await waitFor(() => expect(query()).toBeNull(), WAIT);
    await palette();
    await waitFor(() => expect(section("Recent")).toEqual(["Netflix"]), WAIT);
    fireEvent.keyDown(query(), { key: "Escape" });
    await waitFor(() => expect(query()).toBeNull(), WAIT);

    const [netflix] = await api.listEntries({ scope: { kind: "allVaults" }, search: "Netflix", sort: "title", reversed: false });
    await api.deleteEntry(netflix!.vault, netflix!.id);

    await palette();
    await waitFor(() => expect(options().length).toBeGreaterThan(3), WAIT);
    await waitFor(() => expect(section("Recent")).toEqual([]), WAIT);
  });

  it("shows every match in the Entry list from N more matches", async () => {
    await app();
    await palette("e");
    const more = await option(/^\d+ more matches$/);
    fireEvent.click(more);
    await waitFor(() => expect(query()).toBeNull(), WAIT);
    expect((searchField() as HTMLInputElement).value).toBe("e");
    expect(searchField().getAttribute("placeholder")).toBe("Search all Vaults");
  });

  it("goes to the highlighted Entry with Ctrl Enter", async () => {
    await app();
    await palette("netflix");
    await option("Netflix");
    fireEvent.keyDown(query(), { key: "Enter", ctrlKey: true });
    expect(await screen.findByRole("heading", { name: "Netflix" }, WAIT)).toBeTruthy();
    expect(query()).toBeNull();
  });
});

describe("the keys a shortcut was given", SLOW, () => {
  it("copy from the palette's Entry, even without Ctrl", async () => {
    const api = await app();
    await act(() => api.setShortcut("copyPassword", "F7"));
    const copy = vi.spyOn(api, "copyField");
    await palette("netflix");
    await screen.findByRole("button", { name: "Copy password (F7)" }, WAIT);
    fireEvent.keyDown(query(), { key: "F7" });
    await waitFor(() => expect(copy).toHaveBeenCalledWith(0, "e8", { kind: "password" }), WAIT);
  });

  it("show on every key cap of the shortcut, as soon as they change", async () => {
    const api = await app();
    const caps = (element: Element) => [...element.querySelectorAll("kbd")].map((kbd) => kbd.textContent);
    const tile = () => screen.getByRole("button", { name: "Copy password" });
    expect(caps(tile())).toEqual(["Ctrl", "C"]);

    await act(() => api.setShortcut("copyPassword", "Ctrl Alt P"));
    await waitFor(() => expect(caps(tile())).toEqual(["Ctrl", "Alt", "P"]), WAIT);

    fireEvent.contextMenu(within(screen.getByRole("region", { name: "Entries" })).getByText("Netflix"));
    const item = await screen.findByRole("menuitem", { name: /Copy password/ }, WAIT);
    expect(caps(item)).toEqual(["Ctrl", "Alt", "P"]);
    fireEvent.keyDown(item, { key: "Escape" });

    await palette("netflix");
    expect(await screen.findByRole("button", { name: "Copy password (Ctrl Alt P)" }, WAIT)).toBeTruthy();
  });
});
