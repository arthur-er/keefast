import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";

import { api, backend } from "@/api";
import { createQueryClient, keys } from "@/api/queries";
import { TooltipProvider } from "@/kit";
import { type OpenVaultMode, ShellProvider } from "@/shell/state";

import { NewVault } from "./NewVault";
import { OpenVault, railStep } from "./OpenVault";

// Open a Vault and New Vault over the mock backend: the Caps Lock warning is wired to their master
// password (the warning itself is tested in kit/MasterPassword.test.tsx), and Open a Vault offers
// the Key file that last unlocked a Vault file.

beforeAll(() => {
  // General Settings asks for the desktop's theme, and its switches measure themselves, which
  // jsdom can't.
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
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(() => {
  cleanup();
  (backend as unknown as { reset(): void }).reset();
});

function wrap(children: ReactNode, client = createQueryClient()) {
  return render(
    <QueryClientProvider client={client}>
      <TooltipProvider>
        <ShellProvider>{children}</ShellProvider>
      </TooltipProvider>
    </QueryClientProvider>,
  );
}

async function openVault(mode: OpenVaultMode = "unlock", onModeChange: (mode: OpenVaultMode) => void = () => {}) {
  const snapshot = await api.getWorkspace();
  wrap(<OpenVault snapshot={snapshot} mode={mode} onModeChange={onModeChange} onDone={() => {}} />);
  return mode === "unlock" ? screen.findByLabelText("Master password") : document.body;
}

describe("Open a Vault", () => {
  it("warns while Caps Lock is on", async () => {
    // The unlock pane mounts once the launch is read. Read while the test waits, outside act(),
    // React may run the pane's effects, where the warning starts listening for keys, only after the
    // input is on screen, and a key pressed in between goes unseen (#255). Read before rendering,
    // the pane and its effects are in place when render() returns.
    const client = createQueryClient();
    client.setQueryData(keys.launch, await api.getLaunch());
    wrap(<OpenVault snapshot={await api.getWorkspace()} mode="unlock" onModeChange={() => {}} onDone={() => {}} />, client);
    const input = screen.getByLabelText("Master password");
    expect(screen.queryByText("Caps Lock is on")).toBeNull();

    fireEvent.keyDown(input, { key: "A", modifierCapsLock: true });

    expect(screen.getByText("Caps Lock is on")).toBeTruthy();
  });

  it("offers the Key file that last unlocked the Vault file", async () => {
    (backend as unknown as { simulate(scene: string): void }).simulate("keyFileRemembered");

    await openVault();

    expect(await screen.findByText("Remembered")).toBeTruthy();
    expect(screen.getByText(/Personal\.keyx|Old\.keyx/)).toBeTruthy();
  });

  it("offers a Vault file dropped on the window, with its Key file, to unlock", async () => {
    (backend as unknown as { simulate(scene: string): void }).simulate("drop-vault");

    await openVault();

    expect(await screen.findByRole("heading", { name: "Dropped" })).toBeTruthy();
    expect(screen.getByText("/home/me/Downloads/Dropped.keyx")).toBeTruthy();
  });
});

describe("the rail of Vault files", () => {
  it("moves with the arrow keys, Home and End, and stays within it", () => {
    expect(railStep("ArrowDown", -1, 3)).toBe(0);
    expect(railStep("ArrowDown", 0, 3)).toBe(1);
    expect(railStep("ArrowDown", 2, 3)).toBe(2);
    expect(railStep("ArrowUp", 1, 3)).toBe(0);
    expect(railStep("ArrowUp", 0, 3)).toBe(0);
    expect(railStep("Home", 2, 3)).toBe(0);
    expect(railStep("End", 0, 3)).toBe(2);
    expect(railStep("Enter", 0, 3)).toBeNull();
    expect(railStep("ArrowDown", -1, 0)).toBeNull();
  });

  it("takes the focus from one Vault file to the next with the arrow keys", async () => {
    await openVault();
    const [first, second] = screen.getAllByRole("option");
    first!.focus();

    fireEvent.keyDown(first!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(second);
    fireEvent.keyDown(second!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(first);
  });
});

describe("Settings before unlocking", () => {
  it("are a click away with no Vault unlocked", async () => {
    const modes: OpenVaultMode[] = [];
    await openVault("unlock", (mode) => modes.push(mode));

    fireEvent.click(screen.getByRole("button", { name: "Settings" }));

    expect(modes).toEqual(["settings"]);
  });

  it("show General Settings without Plugins or Agent hosts, which need an unlocked Vault", async () => {
    (backend as unknown as { simulate(scene: string): void }).simulate("unlocked-none");
    await openVault("settings");

    expect(await screen.findByRole("heading", { name: "General Settings" })).toBeTruthy();
    expect(await screen.findByRole("switch", { name: "Remember Key files" })).toBeTruthy();
    expect(screen.queryByText("Agent hosts")).toBeNull();
  });
});

describe("New Vault", () => {
  it("warns while Caps Lock is on", async () => {
    wrap(<NewVault onDone={() => {}} onCancel={() => {}} />);
    const input = await screen.findByLabelText("Master password");

    fireEvent.keyDown(input, { key: "A", modifierCapsLock: true });

    expect(screen.getByText("Caps Lock is on")).toBeTruthy();
  });

  it("says how strong the master password is as it is typed", async () => {
    wrap(<NewVault onDone={() => {}} onCancel={() => {}} />);
    expect(screen.queryByRole("img", { name: /^Strength/ })).toBeNull();

    fireEvent.change(await screen.findByLabelText("Master password"), { target: { value: "correct horse battery staple" } });

    expect(await screen.findByRole("img", { name: /^Strength: \w+, \d+ bits/ })).toBeTruthy();
  });

  it("fills both master password fields with a generated one, shown", async () => {
    wrap(<NewVault onDone={() => {}} onCancel={() => {}} />);
    fireEvent.click(await screen.findByRole("button", { name: /Generate/ }));

    const use = await screen.findByRole("button", { name: /Use password/ });
    await waitFor(() => expect(use.hasAttribute("disabled")).toBe(false));
    fireEvent.click(use);

    const password = screen.getByLabelText<HTMLInputElement>("Master password");
    await waitFor(() => expect(password.value).not.toBe(""));
    expect(screen.getByLabelText<HTMLInputElement>("Repeat the master password").value).toBe(password.value);
    expect(password.type).toBe("text");
  });

  it("says how long unlocking takes with the encryption chosen", async () => {
    wrap(<NewVault onDone={() => {}} onCancel={() => {}} />);

    fireEvent.click(await screen.findByRole("button", { name: /Customize/ }));

    expect((await screen.findByText("Unlocking takes about")).closest(".kc-est")).not.toBeNull();
  });

  it("creates the Vault file in Dropbox when an account is connected", async () => {
    let done = false;
    wrap(<NewVault onDone={() => (done = true)} onCancel={() => {}} />);
    fireEvent.click(await screen.findByRole("radio", { name: "Dropbox" }));
    fireEvent.change(screen.getByLabelText("Vault file"), { target: { value: "Vaults/Shared.kdbx" } });
    fireEvent.change(screen.getByLabelText("Master password"), { target: { value: "correct horse battery staple" } });
    fireEvent.change(screen.getByLabelText("Repeat the master password"), { target: { value: "correct horse battery staple" } });

    fireEvent.submit(screen.getByLabelText("Vault file").closest("form")!);

    await waitFor(() => expect(done).toBe(true), { timeout: 3000 });
    const created = (await api.getWorkspace()).vaults.find((vault) => vault.name === "Shared");
    expect(created?.location).toMatchObject({ provider: "dropbox", path: "/Vaults/Shared.kdbx" });
  });

  it("offers only this computer without a Dropbox account", async () => {
    (backend as unknown as { simulate(scene: string): void }).simulate("dropbox-disconnected");
    wrap(<NewVault onDone={() => {}} onCancel={() => {}} />);
    await screen.findByLabelText("Vault file");
    // Long enough for the Dropbox status to arrive, which shows the choice when connected.
    await new Promise((settled) => setTimeout(settled, 200));

    expect(screen.queryByRole("radio", { name: "Dropbox" })).toBeNull();
  });
});
