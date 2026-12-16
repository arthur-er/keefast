import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VaultSummary } from "@/bindings";

// The Locked Vault card unlocks as Open a Vault does: these tests drive it against a fake
// `unlockVault`, and send it the events the backend would.
const listeners = new Map<string, (payload: unknown) => void>();

vi.mock("@/api", () => {
  class ApiError extends Error {
    constructor(readonly body: { kind: string; message: string; detail: string | null }) {
      super(body.message);
    }
    get kind() {
      return this.body.kind;
    }
    get detail() {
      return this.body.detail;
    }
  }
  return {
    ApiError,
    errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
    onEvent: (name: string, handler: (payload: unknown) => void) => {
      listeners.set(name, handler);
      return () => listeners.delete(name);
    },
    api: { unlockVault: vi.fn(), chooseKeyFile: vi.fn() },
  };
});

const { LockedVault } = await import("./LockedVault");
const { api, ApiError } = await import("@/api");

function locked(keyFile: string | null = null): VaultSummary {
  return {
    id: 1,
    name: "Personal",
    location: { provider: "local", path: "/v/Personal.kdbx", name: "Personal", description: "/v/Personal.kdbx", keyFile },
    state: "locked",
    unsavedChanges: false,
    saving: false,
    saveFailed: false,
    syncStatus: null,
    lastSynced: null,
    entryCount: 0,
    rootGroup: null,
    recycleBin: null,
    browserGroup: null,
    smartLists: { withTotp: 0, recentlyModified: 0, expired: 0 },
    tagColors: [],
    trouble: null,
    unwatched: null,
  };
}

const passwordInput = () => screen.getByLabelText<HTMLInputElement>("Master password");

beforeEach(() => {
  listeners.clear();
  vi.mocked(api.unlockVault).mockReset();
});

afterEach(cleanup);

describe("the Locked Vault card", () => {
  it("warns while Caps Lock is on", () => {
    render(<LockedVault vault={locked()} />);

    fireEvent.keyDown(passwordInput(), { key: "a", modifierCapsLock: true });

    expect(screen.getByRole("status").textContent).toContain("Caps Lock is on");
  });

  it("shows the master password on request, and hides it again when the window loses the focus", () => {
    render(<LockedVault vault={locked()} />);
    expect(passwordInput().type).toBe("password");

    fireEvent.click(screen.getByRole("button", { name: "Show password" }));
    expect(passwordInput().type).toBe("text");

    act(() => {
      fireEvent.blur(window);
    });
    expect(passwordInput().type).toBe("password");
  });

  it("after a wrong password, shakes, says why with the detail, and selects it for the next try", async () => {
    vi.mocked(api.unlockVault).mockRejectedValue(
      new ApiError({ kind: "wrongKey", message: "Wrong master password or Key file.", detail: "HMAC mismatch" }),
    );
    render(<LockedVault vault={locked()} />);
    fireEvent.change(passwordInput(), { target: { value: "hunter2" } });

    fireEvent.click(screen.getByRole("button", { name: /Unlock/ }));

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Wrong master password or Key file.");
    expect(alert.textContent).toContain("HMAC mismatch");
    const input = passwordInput();
    expect(input.closest(".vb-shake")).not.toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(input));
    expect([input.selectionStart, input.selectionEnd]).toEqual([0, "hunter2".length]);
  });

  it("shows the key derivation's progress while it unlocks", async () => {
    vi.mocked(api.unlockVault).mockReturnValue(new Promise(() => {}));
    render(<LockedVault vault={locked()} />);

    fireEvent.click(screen.getByRole("button", { name: /Unlock/ }));

    expect(await screen.findByRole("progressbar", { name: "Deriving the key" })).toBeTruthy();
  });

  it("offers the Key file that last unlocked it, and unlocks with it", async () => {
    vi.mocked(api.unlockVault).mockResolvedValue(1);
    render(<LockedVault vault={locked("/media/usb/Personal.keyx")} />);
    expect(screen.getByText("/media/usb/Personal.keyx")).toBeTruthy();
    expect(screen.getByText("Remembered")).toBeTruthy();

    fireEvent.change(passwordInput(), { target: { value: "hunter2" } });
    fireEvent.click(screen.getByRole("button", { name: /Unlock/ }));

    await waitFor(() =>
      expect(api.unlockVault).toHaveBeenCalledWith(
        { provider: "local", path: "/v/Personal.kdbx" },
        { password: "hunter2", keyFile: "/media/usb/Personal.keyx" },
      ),
    );
  });

  it("takes a Key file dropped on the window into its field, and unlocks nothing by itself", () => {
    render(<LockedVault vault={locked()} />);

    act(() => listeners.get("filesOffered")?.({ keyFile: "/media/usb/Dropped.keyx", pluginPackage: null }));

    expect(screen.getByText("/media/usb/Dropped.keyx")).toBeTruthy();
    expect(screen.queryByText("Remembered")).toBeNull();
    expect(api.unlockVault).not.toHaveBeenCalled();
  });
});
