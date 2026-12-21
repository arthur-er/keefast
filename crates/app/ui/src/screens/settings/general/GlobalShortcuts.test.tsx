import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "@/api";
import type { AppSettings, GlobalShortcutStatus, GlobalShortcutsStatus } from "@/bindings";

import { searchSections } from "../search";
import type { GeneralContext } from "./section";
import { GLOBAL_SHORTCUT_DESCS, GlobalShortcutRow, globalShortcuts } from "./GlobalShortcuts";

// General Settings' Global shortcuts (#212): off until turned on, keys recorded like keefast's
// own shortcuts, refusals shown under the row, and on Wayland the desktop's keys or a note.

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const SHOW_HIDE_OFF: GlobalShortcutStatus = { name: "showHide", keys: null, suggested: "Ctrl Alt K", state: "off", error: null, trigger: null };
const LOCK_ALL_OFF: GlobalShortcutStatus = { name: "lockAll", keys: null, suggested: "Ctrl Alt Shift L", state: "off", error: null, trigger: null };
const SHOW_HIDE_ON: GlobalShortcutStatus = { ...SHOW_HIDE_OFF, keys: "Ctrl Alt K", state: "active" };

function row(shortcut: GlobalShortcutStatus, support: GlobalShortcutsStatus["support"] = "native") {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <GlobalShortcutRow shortcut={shortcut} support={support} />
    </QueryClientProvider>,
  );
}

function refused(message: string) {
  return new ApiError({ kind: "invalid", message, detail: null });
}

describe("Global shortcuts", () => {
  it("are off until turned on, with the keys keefast suggests", async () => {
    const set = vi.spyOn(api, "setGlobalShortcut").mockResolvedValue(null);
    row(SHOW_HIDE_OFF);
    const toggle = screen.getByRole("switch", { name: "Show / hide keefast" });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    expect(screen.queryByRole("button", { name: /Change the keys/ })).toBeNull();
    expect(screen.getByText(GLOBAL_SHORTCUT_DESCS.showHide)).toBeTruthy();

    fireEvent.click(toggle);

    await waitFor(() => expect(set).toHaveBeenCalledWith("showHide", "Ctrl Alt K"));
  });

  it("turn off", async () => {
    const set = vi.spyOn(api, "setGlobalShortcut").mockResolvedValue(null);
    row(SHOW_HIDE_ON);

    fireEvent.click(screen.getByRole("switch", { name: "Show / hide keefast" }));

    await waitFor(() => expect(set).toHaveBeenCalledWith("showHide", null));
  });

  it("take the next keys pressed, ahead of keefast's own shortcuts, and Escape gives up", async () => {
    const set = vi.spyOn(api, "setGlobalShortcut").mockResolvedValue(null);
    const inApp = vi.fn();
    window.addEventListener("keydown", inApp);
    row(SHOW_HIDE_ON);

    fireEvent.click(screen.getByRole("button", { name: "Change the keys of Show / hide keefast" }));
    expect(screen.getByText("Press the new keys…")).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByText("Press the new keys…")).toBeNull();
    expect(set).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Change the keys of Show / hide keefast" }));
    // Modifiers alone are no keys yet.
    fireEvent.keyDown(window, { key: "Control", ctrlKey: true });
    fireEvent.keyDown(window, { key: "j", ctrlKey: true, altKey: true });

    await waitFor(() => expect(set).toHaveBeenCalledWith("showHide", "Ctrl Alt J"));
    expect(set).toHaveBeenCalledTimes(1);
    expect(inApp).not.toHaveBeenCalled();
    window.removeEventListener("keydown", inApp);
  });

  it("stop recording keys on a click elsewhere, so one row records at a time", () => {
    const set = vi.spyOn(api, "setGlobalShortcut").mockResolvedValue(null);
    row(SHOW_HIDE_ON);
    fireEvent.click(screen.getByRole("button", { name: "Change the keys of Show / hide keefast" }));

    fireEvent.click(document.body);

    expect(screen.queryByText("Press the new keys…")).toBeNull();
    fireEvent.keyDown(window, { key: "j", ctrlKey: true, altKey: true });
    expect(set).not.toHaveBeenCalled();
  });

  it("say why keys are refused, such as keys another app has", async () => {
    vi.spyOn(api, "setGlobalShortcut").mockRejectedValue(refused("Ctrl Alt T is taken by another app or by your desktop."));
    row(SHOW_HIDE_ON);

    fireEvent.click(screen.getByRole("button", { name: "Change the keys of Show / hide keefast" }));
    fireEvent.keyDown(window, { key: "t", ctrlKey: true, altKey: true });

    expect((await screen.findByRole("alert")).textContent).toContain("Ctrl Alt T is taken by another app or by your desktop.");
  });

  it("say so when the OS refused their keys at startup", () => {
    row({ ...SHOW_HIDE_ON, keys: "Ctrl Alt T", state: "failed", error: "Ctrl Alt T is taken by another app or by your desktop." });

    expect(screen.getByRole("alert").textContent).toContain("taken by another app");
    expect(screen.getByRole("switch", { name: "Show / hide keefast" }).getAttribute("aria-checked")).toBe("true");
  });

  it("show the keys the desktop gave them on Wayland, which keefast can't record", () => {
    row({ ...SHOW_HIDE_ON, trigger: "Ctrl+Alt+K" }, "portal");

    expect(screen.getByText(/Your desktop gave it Ctrl\+Alt\+K\./)).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Change the keys/ })).toBeNull();
    cleanup();

    row({ ...SHOW_HIDE_ON, state: "pending" }, "portal");
    expect(screen.getByText(/Waiting for your desktop to set its keys/)).toBeTruthy();
    cleanup();

    row(LOCK_ALL_OFF, "portal");
    expect(screen.getByText(/Your desktop sets the keys; keefast suggests Ctrl Alt Shift L\./)).toBeTruthy();
  });

  it("can't be turned on where the desktop has none, and say why", () => {
    const note = "Your desktop doesn't let apps have global shortcuts (Wayland without the desktop portal's GlobalShortcuts).";
    const settings = { globalShortcuts: { support: "unsupported", note, shortcuts: [SHOW_HIDE_OFF, LOCK_ALL_OFF] } } as unknown as AppSettings;
    const section = globalShortcuts({ settings } as GeneralContext)!;
    const items = section.cards.flat();
    expect(items.map((item) => item.id)).toEqual(["globalShortcutsNote", "global-showHide", "global-lockAll"]);
    render(
      <QueryClientProvider client={new QueryClient()}>
        {items.map((item) => (
          <div key={item.id}>{item.render()}</div>
        ))}
      </QueryClientProvider>,
    );

    expect(screen.getByRole("note").textContent).toContain(note);
    expect(screen.getByRole("switch", { name: "Show / hide keefast" }).hasAttribute("disabled")).toBe(true);
    expect(screen.getByRole("switch", { name: "Lock all Vaults" }).hasAttribute("disabled")).toBe(true);
  });

  it("are found by the settings search", () => {
    const settings = { globalShortcuts: { support: "native", note: null, shortcuts: [SHOW_HIDE_OFF, LOCK_ALL_OFF] } } as unknown as AppSettings;
    const section = globalShortcuts({ settings } as GeneralContext)!;
    for (const query of ["global shortcut", "hotkey", "show / hide", "lock all vaults"]) {
      expect(searchSections([section], query).empty).toBe(false);
    }
    expect(searchSections([section], "clipboard").empty).toBe(true);
  });
});
