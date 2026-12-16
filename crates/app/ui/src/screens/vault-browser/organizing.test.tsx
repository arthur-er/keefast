import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The whole app over the mock backend: the Recycle Bin, Duplicate, the Entry and Group menus,
// the breadcrumbs, collapsing Groups and changing several Entries at once (#205).
// Each test loads the app afresh, so it starts from the mock's fake Vaults with GitHub selected.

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

/** Loading the whole app afresh is slow while the rest of the suite runs beside it. */
const SLOW = { timeout: 30_000 };
const WAIT = { timeout: 10_000 };

async function app() {
  vi.resetModules();
  const { createQueryClient } = await import("@/api/queries");
  const { App } = await import("@/App");
  const { TooltipProvider } = await import("@/kit");
  render(
    <QueryClientProvider client={createQueryClient()}>
      <TooltipProvider>
        <App />
      </TooltipProvider>
    </QueryClientProvider>,
  );
  await screen.findByRole("heading", { name: "GitHub" }, WAIT);
  await within(entryList()).findByText("GitHub", {}, WAIT);
}

const entryList = () => screen.getByRole("region", { name: "Entries" });
const row = (title: string) => within(entryList()).getByText(title).closest<HTMLElement>("[role=listitem]")!;
const sidebar = () => screen.getByRole("complementary", { name: "Vaults" });
const crumbs = () => screen.getByRole("navigation", { name: "Breadcrumbs" });

/** A drag's data, as the browser carries it between dragstart and drop. */
function dataTransfer() {
  const data = new Map<string, string>();
  return {
    get types() {
      return [...data.keys()];
    },
    setData: (type: string, value: string) => void data.set(type, value),
    getData: (type: string) => data.get(type) ?? "",
    effectAllowed: "all",
    dropEffect: "none",
  };
}

/** Drags `from` onto `to` as the browser does it. */
function drag(from: HTMLElement, to: HTMLElement) {
  const transfer = dataTransfer();
  fireEvent.dragStart(from, { dataTransfer: transfer });
  fireEvent.dragOver(to, { dataTransfer: transfer });
  fireEvent.drop(to, { dataTransfer: transfer });
}

async function openBin() {
  fireEvent.click(within(sidebar()).getByRole("button", { name: /Recycle Bin/ }));
  await waitFor(() => expect(within(crumbs()).getByText("Recycle Bin")).toBeTruthy(), WAIT);
}

describe("the Recycle Bin", SLOW, () => {
  it("restores an Entry to the Group it was deleted from", async () => {
    await app();
    await openBin();
    fireEvent.mouseDown(await within(entryList()).findByText("Old Yahoo", {}, WAIT), { button: 0 });
    fireEvent.click(await screen.findByRole("button", { name: "Restore" }, WAIT));

    expect(await screen.findByText(/Restored/, {}, WAIT)).toBeTruthy();
    expect(screen.getByText(/to Email/)).toBeTruthy();
    await waitFor(() => expect(within(entryList()).queryByText("Old Yahoo")).toBeNull(), WAIT);
  });

  it("empties in one action, after a confirmation that starts on Cancel", async () => {
    await app();
    await openBin();
    await within(entryList()).findByText("Old Yahoo", {}, WAIT);
    fireEvent.click(within(entryList()).getByRole("button", { name: "Empty Recycle Bin…" }));

    const dialog = await screen.findByRole("dialog", { name: "Empty the Recycle Bin?" }, WAIT);
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: /Cancel/ }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Empty Recycle Bin" }));

    await waitFor(() => expect(within(entryList()).queryByText("Old Yahoo")).toBeNull(), WAIT);
  });

  it("offers Undo after a delete, which puts the Entry back", async () => {
    await app();
    fireEvent.keyDown(window, { key: "Delete" });
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }, WAIT));
    expect(await screen.findByText("Restored", {}, WAIT)).toBeTruthy();
    await waitFor(() => expect(within(entryList()).getByText("GitHub")).toBeTruthy(), WAIT);
  });
});

describe("Entries", SLOW, () => {
  it("duplicates the selected Entry with Ctrl D and shows the copy", async () => {
    await app();
    fireEvent.keyDown(window, { key: "d", ctrlKey: true });
    expect(await screen.findByRole("heading", { name: "GitHub - Copy" }, WAIT)).toBeTruthy();
  });

  it("moves, tags, colours and deletes several selected Entries at once", async () => {
    await app();
    fireEvent.mouseDown(row("Google"), { button: 0, ctrlKey: true });
    const bar = await screen.findByRole("toolbar", { name: "Selected Entries" }, WAIT);
    expect(within(bar).getByText("2 selected")).toBeTruthy();

    fireEvent.click(within(bar).getByRole("button", { name: "Add a tag" }));
    const tag = await screen.findByRole("textbox", { name: "Tag for 2 Entries" }, WAIT);
    fireEvent.change(tag, { target: { value: "shared" } });
    fireEvent.keyDown(tag, { key: "Enter" });
    expect(await screen.findByText(/Tagged 2 Entries/, {}, WAIT)).toBeTruthy();

    fireEvent.click(within(bar).getByRole("button", { name: "Move to Group…" }));
    const find = await screen.findByRole("combobox", { name: "Find a Group" }, WAIT);
    fireEvent.change(find, { target: { value: "Finance" } });
    fireEvent.keyDown(find, { key: "Enter" });
    expect(await screen.findByText(/to Finance/, {}, WAIT)).toBeTruthy();

    // A menu opens on the press, as Radix's do.
    fireEvent.pointerDown(within(bar).getByRole("button", { name: "Set Colour" }), { button: 0, ctrlKey: false, pointerType: "mouse" });
    fireEvent.click(await screen.findByRole("menuitem", { name: "Red" }, WAIT));
    expect(await screen.findByText(/Coloured 2 Entries/, {}, WAIT)).toBeTruthy();

    fireEvent.click(within(bar).getByRole("button", { name: "Delete 2 Entries" }));
    expect(await screen.findByText(/Moved 2 Entries to the Recycle Bin/, {}, WAIT)).toBeTruthy();
    await waitFor(() => expect(within(entryList()).queryByText("Google")).toBeNull(), WAIT);
  });
});

describe("dragging", SLOW, () => {
  it("moves an Entry dropped on a sidebar Group, and deletes one dropped on the Recycle Bin", async () => {
    await app();
    drag(row("GitHub"), within(sidebar()).getByRole("button", { name: /^Finance/ }));
    expect(await screen.findByText(/Moved 1 Entry to Finance/, {}, WAIT)).toBeTruthy();

    drag(row("Google"), within(sidebar()).getByRole("button", { name: /Recycle Bin/ }));
    expect(await screen.findByText(/Moved 1 Entry to the Recycle Bin/, {}, WAIT)).toBeTruthy();
  });

  it("moves a Group dropped on another under it", async () => {
    await app();
    drag(within(sidebar()).getByRole("button", { name: /^Finance/ }), within(sidebar()).getByRole("button", { name: /^Email/ }));
    expect(await screen.findByText(/Moved the Group to/, {}, WAIT)).toBeTruthy();
    expect(await within(sidebar()).findByRole("button", { name: "Collapse Email" }, WAIT)).toBeTruthy();
  });
});

describe("Groups and the breadcrumbs", SLOW, () => {
  it("renames the Group shown with F2", async () => {
    await app();
    fireEvent.click(within(sidebar()).getByRole("button", { name: /^Finance/ }));
    await waitFor(() => expect(within(crumbs()).getByText("Finance")).toBeTruthy(), WAIT);
    fireEvent.keyDown(window, { key: "F2" });
    expect((await screen.findByRole("textbox", { name: "Group name" }, WAIT)).getAttribute("value")).toBe("Finance");
  });

  it("make a subgroup, collapse its parent, and go back up by a breadcrumb", async () => {
    await app();
    const email = within(sidebar()).getByRole("button", { name: /^Email/ });
    fireEvent.contextMenu(email);
    fireEvent.click(await screen.findByRole("menuitem", { name: "New subgroup" }, WAIT));
    const name = await screen.findByRole("textbox", { name: "Group name" }, WAIT);
    fireEvent.change(name, { target: { value: "Work mail" } });
    fireEvent.keyDown(name, { key: "Enter" });
    expect(await within(sidebar()).findByRole("button", { name: /^Work mail/ }, WAIT)).toBeTruthy();

    fireEvent.click(within(sidebar()).getByRole("button", { name: "Collapse Email" }));
    await waitFor(() => expect(within(sidebar()).queryByRole("button", { name: /^Work mail/ })).toBeNull(), WAIT);
    fireEvent.click(within(sidebar()).getByRole("button", { name: "Expand Email" }));
    fireEvent.click(await within(sidebar()).findByRole("button", { name: /^Work mail/ }, WAIT));

    await waitFor(() => expect(within(crumbs()).getByText("Work mail")).toBeTruthy(), WAIT);
    fireEvent.click(within(crumbs()).getByRole("button", { name: "Email" }));
    await waitFor(() => expect(within(crumbs()).queryByText("Work mail")).toBeNull(), WAIT);
    expect(within(crumbs()).getByText("Email").getAttribute("aria-current")).toBe("location");
  });

  it("sets the Browser group from a Group's menu", async () => {
    await app();
    fireEvent.contextMenu(within(sidebar()).getByRole("button", { name: /^Finance/ }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Set as Browser group" }, WAIT));
    expect(await screen.findByText(/now go to/, {}, WAIT)).toBeTruthy();
  });
});
