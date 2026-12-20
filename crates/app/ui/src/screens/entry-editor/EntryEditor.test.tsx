import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The whole app over the mock backend: the Entry editor's unsaved changes against every way out,
// and its password generator's keys.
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
  // The command palette's list measures itself.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(cleanup);

/** Loading the whole app afresh is slow while the rest of the suite runs beside it. */
const SLOW = { timeout: 20_000 };

async function editing() {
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
  await screen.findByRole("heading", { name: "GitHub" }, { timeout: 10_000 });
  fireEvent.keyDown(window, { key: "e" });
  return screen.findByLabelText("Title", {}, { timeout: 10_000 });
}

/** Retitles the Entry being edited, leaving unsaved changes. */
function change(title: HTMLElement) {
  fireEvent.change(title, { target: { value: "GitHub (work)" } });
}

const asked = () => screen.queryByRole("dialog", { name: /Discard your changes to “GitHub”\?/ });
const stillEditing = () => screen.queryByLabelText("Title") !== null;

describe("leaving the Entry editor", SLOW, () => {
  it("leaves at once with nothing changed", async () => {
    await editing();

    fireEvent.keyDown(window, { key: "Escape" });

    await waitFor(() => expect(stillEditing()).toBe(false));
    expect(asked()).toBeNull();
  });

  it("asks before Escape drops unsaved changes, and Keep editing keeps them", async () => {
    const title = await editing();
    change(title);

    fireEvent.keyDown(window, { key: "Escape" });
    expect(await screen.findByRole("dialog", { name: /Discard your changes/ })).toBeTruthy();
    // Keep editing has the focus, so Enter can't discard.
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Keep editing" }));
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));

    await waitFor(() => expect(asked()).toBeNull());
    expect(screen.getByLabelText<HTMLInputElement>("Title").value).toBe("GitHub (work)");
  });

  it("asks before Cancel drops unsaved changes, and Discard leaves", async () => {
    const title = await editing();
    change(title);

    fireEvent.click(screen.getByRole("button", { name: /^Cancel/ }));
    fireEvent.click(await screen.findByRole("button", { name: "Discard" }));

    await waitFor(() => expect(stillEditing()).toBe(false));
  });

  it("asks before a Sidebar click takes the user elsewhere, and goes there once discarded", async () => {
    const title = await editing();
    change(title);

    fireEvent.click(screen.getByRole("button", { name: /^With TOTP/ }));
    expect(await screen.findByRole("dialog", { name: /Discard your changes/ })).toBeTruthy();
    expect(stillEditing()).toBe(true);
    // The Sidebar is under the question, hidden from it.
    expect(screen.getByRole("button", { name: /^With TOTP/, hidden: true }).getAttribute("aria-current")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Discard" }));
    await waitFor(() => expect(screen.getByRole("button", { name: /^With TOTP/ }).getAttribute("aria-current")).toBe("page"));
    expect(stillEditing()).toBe(false);
  });

  it("asks before a shortcut opens Settings", async () => {
    const title = await editing();
    change(title);

    fireEvent.keyDown(window, { key: ",", ctrlKey: true });
    expect(await screen.findByRole("dialog", { name: /Discard your changes/ })).toBeTruthy();
    expect(stillEditing()).toBe(true);
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    await waitFor(() => expect(asked()).toBeNull());
    expect(stillEditing()).toBe(true);
  });
});

describe("quitting from the Entry editor", SLOW, () => {
  const quitAsked = () => screen.queryByRole("alertdialog", { name: /and quit\?|before quitting\?/ });
  /** The question about quitting takes a round trip to the backend, slower beside the rest of the suite. */
  const ASKED = { timeout: 10_000 };

  it("asks before Ctrl Q drops unsaved changes, and Keep editing returns to them", async () => {
    const title = await editing();
    change(title);

    fireEvent.keyDown(title, { key: "q", ctrlKey: true });
    expect(await screen.findByRole("alertdialog", { name: "Discard your changes to “GitHub” and quit?" }, ASKED)).toBeTruthy();
    // The question about quitting is the only one: the editor's own isn't asked as well.
    expect(asked()).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /^Keep editing/ }));

    await waitFor(() => expect(quitAsked()).toBeNull());
    expect(screen.getByLabelText<HTMLInputElement>("Title").value).toBe("GitHub (work)");
  });

  it("asks before Quit keefast in the command palette drops them", async () => {
    const title = await editing();
    change(title);

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const input = await waitFor(() => {
      const found = document.querySelector<HTMLInputElement>("[cmdk-input]");
      expect(found).toBeTruthy();
      return found!;
    });
    fireEvent.change(input, { target: { value: "Quit keefast" } });
    const quit = await waitFor(() => {
      const found = screen.queryAllByRole("option").find((option) => option.querySelector(".lbl")?.textContent === "Quit keefast");
      expect(found).toBeTruthy();
      return found!;
    });
    fireEvent.click(quit);

    expect(await screen.findByRole("alertdialog", { name: "Discard your changes to “GitHub” and quit?" }, ASKED)).toBeTruthy();
    expect(asked()).toBeNull();
  });

  it("quits at once with nothing changed", async () => {
    const title = await editing();
    const { api } = await import("@/api");
    const quit = vi.spyOn(api, "quit");

    fireEvent.keyDown(title, { key: "q", ctrlKey: true });

    // Asked to quit, with nothing to ask the user: the app would exit here.
    await waitFor(() => expect(quit).toHaveBeenCalledTimes(1));
    await quit.mock.results[0]!.value;
    expect((await api.getWorkspace()).pendingQuit).toBeNull();
    expect(quitAsked()).toBeNull();
    expect(asked()).toBeNull();
  });

  it("asks once with unsaved changes in a Vault too", async () => {
    const title = await editing();
    const { api } = await import("@/api");
    await api.setAutosave(false);
    const personal = (await api.getWorkspace()).vaults.find((vault) => vault.name === "Personal")!;
    const entries = await api.listEntries({ scope: { kind: "vault", vault: personal.id }, search: "", sort: "title", reversed: false });
    await api.deleteEntry(personal.id, entries.find((entry) => entry.title !== "GitHub")!.id);
    change(title);

    fireEvent.keyDown(title, { key: "q", ctrlKey: true });

    const question = await screen.findByRole("alertdialog", { name: "“Personal” has unsaved changes. Save them before quitting?" }, ASKED);
    expect(within(question).getByText(/Your changes to “GitHub” in the Entry editor aren't in a Vault yet/)).toBeTruthy();
    expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
    expect(asked()).toBeNull();
    fireEvent.click(within(question).getByRole("button", { name: /^Keep editing/ }));
    await waitFor(() => expect(quitAsked()).toBeNull());
    expect(screen.getByLabelText<HTMLInputElement>("Title").value).toBe("GitHub (work)");
  });

  it("stops telling the backend about a draft once it is discarded", async () => {
    const title = await editing();
    const { api } = await import("@/api");
    change(title);
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.click(await screen.findByRole("button", { name: "Discard" }));
    await waitFor(() => expect(stillEditing()).toBe(false));

    await api.quit();

    expect((await api.getWorkspace()).pendingQuit).toBeNull();
  });
});

describe("the password generator", SLOW, () => {
  it("takes R and Enter at once after Ctrl G from the password field", async () => {
    await editing();
    const field = screen.getByLabelText<HTMLInputElement>("Password");
    field.focus();

    fireEvent.keyDown(field, { key: "g", ctrlKey: true });
    const popover = await screen.findByRole("dialog", { name: "Generate a password" });
    expect(popover.contains(document.activeElement)).toBe(true);
    const preview = () => popover.querySelector(".pv")?.textContent ?? "";
    await waitFor(() => expect(preview()).not.toBe(""));

    const first = preview();
    fireEvent.keyDown(document.activeElement!, { key: "r" });
    await waitFor(() => expect(preview()).not.toBe(first));
    // R generated another password rather than typing into the field.
    expect(field.value).not.toContain("r");

    const generated = preview();
    fireEvent.keyDown(document.activeElement!, { key: "Enter" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Generate a password" })).toBeNull());
    expect(screen.getByLabelText<HTMLInputElement>("Password").value).toBe(generated);
  });
});

describe("editing an Entry", SLOW, () => {
  it("puts the focus on Title", async () => {
    const title = await editing();
    await waitFor(() => expect(document.activeElement).toBe(title));
  });

  it("copies a changed password before Done, through the auto-clearing clipboard", async () => {
    await editing();
    const { api } = await import("@/api");
    const copy = vi.spyOn(api, "copyText");
    const save = vi.spyOn(api, "updateEntry");
    const field = screen.getByLabelText<HTMLInputElement>("Password");
    fireEvent.change(field, { target: { value: "not-saved-yet-91" } });

    fireEvent.click(within(field.parentElement!).getByRole("button", { name: "Copy" }));

    await waitFor(() => expect(copy).toHaveBeenCalledWith("not-saved-yet-91", true));
    expect(save).not.toHaveBeenCalled();
  });

  it("saves another URL the Entry is for as a KP2A_URL field", async () => {
    await editing();
    const { api } = await import("@/api");
    const save = vi.spyOn(api, "updateEntry");

    fireEvent.click(screen.getByRole("button", { name: "Add another URL the Entry is for" }));
    fireEvent.change(await screen.findByLabelText("Other URL 1"), { target: { value: "https://gist.github.com" } });
    fireEvent.keyDown(window, { key: "s", ctrlKey: true });

    await waitFor(() => expect(save).toHaveBeenCalledOnce());
    expect(save.mock.calls[0]![2].customFields).toContainEqual(expect.objectContaining({ name: "KP2A_URL", value: "https://gist.github.com" }));
  });

  it("asks before removing an attachment, Cancel first", async () => {
    await editing();
    const { api } = await import("@/api");
    const remove = vi.spyOn(api, "removeAttachment");
    const attachments = screen.getByLabelText("Attachments");

    fireEvent.click(within(attachments).getByRole("button", { name: "Remove" }));
    const asked = await screen.findByRole("dialog", { name: /Remove github-recovery-codes.txt\?/ });
    expect(document.activeElement).toBe(within(asked).getByRole("button", { name: "Cancel" }));
    fireEvent.click(within(asked).getByRole("button", { name: "Cancel" }));

    await waitFor(() => expect(screen.queryByRole("dialog", { name: /Remove github/ })).toBeNull());
    expect(remove).not.toHaveBeenCalled();
    fireEvent.click(within(attachments).getByRole("button", { name: "Remove" }));
    fireEvent.click(within(await screen.findByRole("dialog", { name: /Remove github/ })).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(remove).toHaveBeenCalledOnce());
  });
});
