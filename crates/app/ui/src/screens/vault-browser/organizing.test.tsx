import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The whole app over the mock backend: the Recycle Bin, Duplicate, the Entry and Group menus,
// the breadcrumbs, collapsing Groups, changing several Entries at once (#205), and dragging
// Entries and Groups with the pointer (#247).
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
  const { api } = await import("@/api");
  render(
    <QueryClientProvider client={createQueryClient()}>
      <TooltipProvider>
        <App />
      </TooltipProvider>
    </QueryClientProvider>,
  );
  await screen.findByRole("heading", { name: "GitHub" }, WAIT);
  await within(entryList()).findByText("GitHub", {}, WAIT);
  return api;
}

const entryList = () => screen.getByRole("region", { name: "Entries" });
const row = (title: string) => within(entryList()).getByText(title).closest<HTMLElement>("[role=listitem]")!;
const sidebar = () => screen.getByRole("complementary", { name: "Vaults" });
const crumbs = () => screen.getByRole("navigation", { name: "Breadcrumbs" });

const group = (name: string) => within(sidebar()).getByRole("button", { name: new RegExp(`^${name}`) });
/** Whether the sidebar shows that a drop on `target` would land there. */
const highlighted = (target: HTMLElement) => target.closest(".vb-drop")!.classList.contains("is-drop");

/** The mouse, as the webview reports it: one pointer, the primary button. */
const MOUSE = { pointerId: 1, pointerType: "mouse", button: 0 };

/** Presses on `from` and moves past the few pixels a drag waits for, to over `to`. */
function dragOver(from: HTMLElement, to: HTMLElement) {
  document.elementFromPoint = () => to;
  fireEvent.pointerDown(from, { ...MOUSE, clientX: 10, clientY: 10 });
  fireEvent.mouseDown(from, { button: 0 });
  fireEvent.pointerMove(from, { ...MOUSE, clientX: 12, clientY: 11 });
  fireEvent.pointerMove(from, { ...MOUSE, clientX: 40, clientY: 80 });
}

/** Lets go of the button pressed on `from`, with the click the browser fires after. */
function letGo(from: HTMLElement) {
  fireEvent.pointerUp(from, { ...MOUSE, clientX: 40, clientY: 80 });
  fireEvent.mouseUp(from, { button: 0 });
  fireEvent.click(from, { button: 0 });
}

/** Drags `from` onto `to` with the mouse. */
function drag(from: HTMLElement, to: HTMLElement) {
  dragOver(from, to);
  letGo(from);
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
    drag(row("GitHub"), group("Finance"));
    expect(await screen.findByText(/Moved 1 Entry to Finance/, {}, WAIT)).toBeTruthy();

    drag(row("Google"), within(sidebar()).getByRole("button", { name: /Recycle Bin/ }));
    expect(await screen.findByText(/Moved 1 Entry to the Recycle Bin/, {}, WAIT)).toBeTruthy();
  });

  it("shows the Group under the pointer takes the drop, and nothing else", async () => {
    await app();
    dragOver(row("GitHub"), group("Finance"));
    await waitFor(() => expect(highlighted(group("Finance"))).toBe(true), WAIT);
    expect(highlighted(group("Email"))).toBe(false);
    letGo(row("GitHub"));
    await waitFor(() => expect(highlighted(group("Finance"))).toBe(false), WAIT);
  });

  it("moves every marked Entry together, and keeps them marked", async () => {
    await app();
    fireEvent.mouseDown(row("Google"), { button: 0, ctrlKey: true });
    const bar = await screen.findByRole("toolbar", { name: "Selected Entries" }, WAIT);
    expect(within(bar).getByText("2 selected")).toBeTruthy();

    drag(row("Google"), group("Finance"));
    expect(await screen.findByText(/Moved 2 Entries to Finance/, {}, WAIT)).toBeTruthy();
    // The click after letting go would have selected Google alone.
    expect(within(screen.getByRole("toolbar", { name: "Selected Entries" })).getByText("2 selected")).toBeTruthy();
  });

  it("selects on a press that doesn't move, and moves nothing", async () => {
    const api = await app();
    const moveEntries = vi.spyOn(api, "moveEntries");
    document.elementFromPoint = () => group("Finance");
    fireEvent.pointerDown(row("Google"), { ...MOUSE, clientX: 10, clientY: 10 });
    fireEvent.mouseDown(row("Google"), { button: 0 });
    fireEvent.pointerMove(row("Google"), { ...MOUSE, clientX: 12, clientY: 11 });
    letGo(row("Google"));

    expect(await screen.findByRole("heading", { name: "Google" }, WAIT)).toBeTruthy();
    expect(moveEntries).not.toHaveBeenCalled();
  });

  it("puts nothing down when Escape is pressed during the drag", async () => {
    const api = await app();
    const moveEntries = vi.spyOn(api, "moveEntries");
    dragOver(row("GitHub"), group("Finance"));
    await waitFor(() => expect(highlighted(group("Finance"))).toBe(true), WAIT);

    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(highlighted(group("Finance"))).toBe(false), WAIT);
    letGo(row("GitHub"));

    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(moveEntries).not.toHaveBeenCalled();
    expect(screen.queryByText(/Moved/)).toBeNull();
    expect(screen.getByRole("heading", { name: "GitHub" })).toBeTruthy();
  });

  it("moves a Group dropped on another under it", async () => {
    await app();
    drag(group("Finance"), group("Email"));
    expect(await screen.findByText(/Moved the Group to/, {}, WAIT)).toBeTruthy();
    expect(await within(sidebar()).findByRole("button", { name: "Collapse Email" }, WAIT)).toBeTruthy();
  });

  it("refuses to move a Group into its own subgroup", async () => {
    const api = await app();
    drag(group("Finance"), group("Email"));
    expect(await screen.findByText(/Moved the Group to/, {}, WAIT)).toBeTruthy();
    await within(sidebar()).findByRole("button", { name: "Collapse Email" }, WAIT);
    const moveGroup = vi.spyOn(api, "moveGroup");

    drag(group("Email"), group("Finance"));
    expect(await screen.findByText(/can't move into its own subgroups/, {}, WAIT)).toBeTruthy();
    expect(moveGroup).not.toHaveBeenCalled();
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
