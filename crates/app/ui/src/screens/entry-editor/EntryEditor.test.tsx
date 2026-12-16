import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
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
