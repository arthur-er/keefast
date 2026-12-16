import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The whole app over the mock backend: the Entry detail's password in colour and Large Type, its
// other URLs, notes, next TOTP code, Group and tag chips and dates (#208). Each test loads the
// app afresh, so it starts from the mock's fake Vaults with GitHub selected.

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
const crumbs = () => screen.getByRole("navigation", { name: "Breadcrumbs" });


describe("the password", SLOW, () => {
  it("shows whole when revealed, digits and symbols coloured apart from letters", async () => {
    await app();
    fireEvent.click(screen.getByRole("button", { name: "Show password" }));
    const shown = await screen.findByLabelText("Password", { selector: ".vb-pw-shown" }, WAIT);
    expect(shown.textContent).toBe("x7#Lq9!vR2mZ@pW4");
    expect([...shown.querySelectorAll(".d")].map((run) => run.textContent).join("")).toBe("7924");
    expect([...shown.querySelectorAll(".s")].map((run) => run.textContent).join("")).toBe("#!@");
  });

  it("shows and hides with its own shortcut", async () => {
    await app();
    fireEvent.keyDown(window, { key: "H", ctrlKey: true, shiftKey: true });
    expect((await screen.findByLabelText("Password", { selector: ".vb-pw-shown" }, WAIT)).textContent).toBe("x7#Lq9!vR2mZ@pW4");
    fireEvent.keyDown(window, { key: "H", ctrlKey: true, shiftKey: true });
    await waitFor(() => expect(document.querySelector(".vb-pw-shown")).toBeNull(), WAIT);
  });

  it("shows in Large Type, numbered, until Escape, leaving the window or the Vault locking", async () => {
    const api = await app();
    const open = async () => {
      fireEvent.click(screen.getByRole("button", { name: "Show in Large Type" }));
      return screen.findByRole("dialog", { name: "Password of GitHub" }, WAIT);
    };
    const dialog = await open();
    const cells = [...within(dialog).getByLabelText("Password in Large Type").querySelectorAll(".cell")];
    expect(cells.map((cell) => cell.firstChild?.textContent).join("")).toBe("x7#Lq9!vR2mZ@pW4");
    expect(cells.map((cell) => cell.lastChild?.textContent)).toEqual(Array.from({ length: 16 }, (_, index) => String(index + 1)));

    fireEvent.keyDown(dialog, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Password of GitHub" })).toBeNull(), WAIT);

    await open();
    act(() => void window.dispatchEvent(new Event("blur")));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Password of GitHub" })).toBeNull(), WAIT);

    await open();
    await act(() => api.lockVault(0));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Password of GitHub" })).toBeNull(), WAIT);
  });
});

describe("the Entry's other URLs, notes and next TOTP code", SLOW, () => {
  it("opens and copies each other URL", async () => {
    const api = await app();
    const open = vi.spyOn(api, "openEntryUrl");
    const copy = vi.spyOn(api, "copyField");
    fireEvent.click(screen.getByRole("button", { name: /api\.github\.com/ }));
    await waitFor(() => expect(open).toHaveBeenCalledWith(0, "e1", { kind: "additionalUrl", index: 1 }), WAIT);
    fireEvent.click(screen.getAllByRole("button", { name: "Copy Also for" })[0]!);
    await waitFor(() => expect(copy).toHaveBeenCalledWith(0, "e1", { kind: "additionalUrl", index: 0 }), WAIT);
  });

  it("copies the notes, and opens the web addresses written in them", async () => {
    const api = await app();
    const open = vi.spyOn(api, "openEntryUrl");
    const copy = vi.spyOn(api, "copyField");
    fireEvent.click(screen.getByRole("button", { name: "Copy notes" }));
    await waitFor(() => expect(copy).toHaveBeenCalledWith(0, "e1", { kind: "notes" }), WAIT);

    const link = screen.getByRole("button", { name: "https://github.com/settings/security" });
    expect(link.closest(".vb-notes")?.textContent).toBe("Recovery codes in attachment. Lost them? https://github.com/settings/security");
    fireEvent.click(link);
    await waitFor(() => expect(open).toHaveBeenCalledWith(0, "e1", { kind: "inNotes", url: "https://github.com/settings/security" }), WAIT);
  });

  it("copies the next TOTP code with a click", async () => {
    const api = await app();
    const copy = vi.spyOn(api, "copyField");
    fireEvent.click(await screen.findByRole("button", { name: "Copy the next TOTP code" }, WAIT));
    await waitFor(() => expect(copy).toHaveBeenCalledWith(0, "e1", { kind: "nextTotp" }), WAIT);
    expect(await screen.findByText("Copied", { selector: ".vb-totp-next" }, WAIT)).toBeTruthy();
  });
});

describe("an attachment's preview", SLOW, () => {
  it("copies the text as a secret and saves the file", async () => {
    const api = await app();
    const copy = vi.spyOn(api, "copyText");
    const save = vi.spyOn(api, "saveAttachment");
    const tab = screen.getByRole("tab", { name: /Files/ });
    fireEvent.mouseDown(tab, { button: 0 });
    fireEvent.click(tab);
    fireEvent.click(await screen.findByRole("button", { name: "Preview" }, WAIT));
    const dialog = await screen.findByRole("dialog", { name: "github-recovery-codes.txt" }, WAIT);
    fireEvent.click(await within(dialog).findByRole("button", { name: "Copy" }, WAIT));
    await waitFor(() => expect(copy).toHaveBeenCalledWith(expect.any(String), true), WAIT);
    const text = (await api.previewAttachment(0, "e1", 0)) as { kind: "text"; text: string };
    expect(copy.mock.calls[0]![0]).toBe(text.text);
    fireEvent.click(within(dialog).getByRole("button", { name: /Save/ }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(0, "e1", 0), WAIT);
  });
});

describe("the Entry's details", SLOW, () => {
  it("goes to its Group or a tag from their chips, and removes a tag with ×", async () => {
    await app();
    fireEvent.click(screen.getByRole("button", { name: "Remove tag dev" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Remove tag dev" })).toBeNull(), WAIT);
    expect(screen.getByRole("button", { name: "Remove tag 2fa" })).toBeTruthy();

    fireEvent.click(screen.getByTitle("Show the Entries tagged 2fa"));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Search Entries" }).getAttribute("placeholder")).toBe("Search tag 2fa"), WAIT);
    await waitFor(() => expect(titles()).toEqual(expect.arrayContaining(["GitHub", "Proton Mail", "Stripe", "Apple ID"])), WAIT);

    fireEvent.click(screen.getByTitle("Show this Group's Entries"));
    await waitFor(() => expect(within(crumbs()).getByText("Personal")).toBeTruthy(), WAIT);
  });

  it("gives the dates' exact time on hover", async () => {
    await app();
    const times = [...document.querySelectorAll(".vb-fields time")];
    expect(times).toHaveLength(2);
    for (const time of times) expect(time.getAttribute("title")).toMatch(/^\w{3} \d{1,2}, \d{4}, \d{2}:\d{2}:\d{2}$/);
  });
});
