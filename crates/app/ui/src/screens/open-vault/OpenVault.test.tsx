import { QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";

import { api, backend } from "@/api";
import { createQueryClient } from "@/api/queries";
import { TooltipProvider } from "@/kit";
import { type OpenVaultMode, ShellProvider } from "@/shell/state";

import { NewVault } from "./NewVault";
import { OpenVault } from "./OpenVault";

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

function wrap(children: ReactNode) {
  return render(
    <QueryClientProvider client={createQueryClient()}>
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
    const input = await openVault();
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
});

describe("New Vault", () => {
  it("warns while Caps Lock is on", async () => {
    wrap(<NewVault onDone={() => {}} onCancel={() => {}} />);
    const input = await screen.findByLabelText("Master password");

    fireEvent.keyDown(input, { key: "A", modifierCapsLock: true });

    expect(screen.getByText("Caps Lock is on")).toBeTruthy();
  });
});
