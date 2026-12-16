import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { VaultSummary } from "@/bindings";

vi.mock("@/api", () => ({
  ApiError: class extends Error {},
  errorMessage: (error: unknown) => String(error),
  api: {
    dropboxStatus: vi.fn(async () => ({ available: true, account: { name: "Arthur", email: "arthur@example.com" }, connecting: false })),
    dropboxConnect: vi.fn(async () => ({ name: "Arthur", email: "arthur@example.com" })),
    dropboxCancelConnect: vi.fn(async () => null),
    syncNow: vi.fn(async () => 1),
  },
}));

const { api } = await import("@/api");
const { SyncDetail } = await import("./SyncDetail");

const vault = (changes: Partial<VaultSummary>) =>
  ({
    id: 1,
    name: "Personal",
    location: { provider: "dropbox", description: "/Vaults/Personal.kdbx" },
    state: "unlocked",
    syncStatus: "offline",
    lastSynced: null,
    trouble: null,
    unwatched: null,
    ...changes,
  }) as unknown as VaultSummary;

function show(summary: VaultSummary) {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <SyncDetail vault={summary} />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("a Dropbox Vault's Sync status", () => {
  it("says why a sync failed and offers to reconnect when that fixes it", async () => {
    show(vault({ trouble: { reason: "Dropbox no longer lets keefast in.", reconnect: true } }));

    expect(await screen.findByText("Dropbox no longer lets keefast in.")).toBeTruthy();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: /Reconnect/ })));

    expect(api.dropboxConnect).toHaveBeenCalledOnce();
    expect(screen.queryByRole("button", { name: /Retry/ })).toBeNull();
  });

  it("retries a sync that failed for another reason", async () => {
    show(vault({ syncStatus: "error", trouble: { reason: "Your Dropbox is full.", reconnect: false } }));

    expect(await screen.findByText("Your Dropbox is full.")).toBeTruthy();
    await act(async () => fireEvent.click(screen.getByRole("button", { name: /Retry/ })));

    expect(api.syncNow).toHaveBeenCalledOnce();
    expect(api.dropboxConnect).not.toHaveBeenCalled();
  });

  it("says nothing of trouble once synced", async () => {
    show(vault({ syncStatus: "synced", trouble: { reason: "Your Dropbox is full.", reconnect: false } }));

    expect(await screen.findByText("Synced")).toBeTruthy();
    expect(screen.queryByText("Your Dropbox is full.")).toBeNull();
  });
});
