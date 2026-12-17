import type { ReactNode } from "react";
import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { keys } from "@/api/queries";
import type { WorkspaceSnapshot } from "@/bindings";
import { dismissToast, Toaster } from "@/kit";

const listeners = new Set<() => void>();

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => (error instanceof Error ? error.message : String(error)),
  onEvent: (name: string, handler: () => void) => {
    if (name === "clipboardCleared") {
      listeners.add(handler);
      return () => listeners.delete(handler);
    }
    return () => {};
  },
  api: {
    getWorkspace: vi.fn(),
    clearClipboardNow: vi.fn(async () => {
      listeners.forEach((handler) => handler());
      return null;
    }),
  },
}));

const { ClipboardIndicator, useClearClipboardCommand } = await import("./ClipboardIndicator");
const { useAppCommands } = await import("./commands");
const { api } = await import("@/api");

function snapshot(clipboardClearsIn: number | null, revision = 1): WorkspaceSnapshot {
  return {
    revision,
    vaults: [],
    view: { scope: { kind: "allVaults" }, entry: null },
    saveStatus: "saved",
    vaultToUnlock: null,
    recentVaults: [],
    tags: [],
    pendingQuit: null,
    pendingLock: null,
    pendingPairing: null,
    pendingAccess: null,
    pendingLogin: null,
    pendingAgentPrompt: null,
    pendingAgentConsent: null,
    pendingAgentPairingRequest: null,
    clipboardClearsIn,
    dropboxAvailable: false,
    configError: null,
  };
}

/** A newer snapshot, as after another copy; TanStack Query tells components on a timer. */
function refetched(client: QueryClient, newer: WorkspaceSnapshot) {
  act(() => {
    client.setQueryData(keys.workspace, newer);
    vi.advanceTimersByTime(0);
  });
}

function mount(initial: WorkspaceSnapshot) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
  client.setQueryData(keys.workspace, initial);
  const rendered = render(
    <QueryClientProvider client={client}>
      <ClipboardIndicator />
      <Toaster />
    </QueryClientProvider>,
  );
  return { client, ...rendered };
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date("2026-12-16T12:00:00Z"));
  listeners.clear();
  vi.clearAllMocks();
  dismissToast();
});

afterEach(() => {
  dismissToast();
  cleanup();
  vi.useRealTimers();
});

describe("The clipboard's countdown in the toolbar", () => {
  it("isn't shown while nothing waits to be cleared", () => {
    mount(snapshot(null));
    expect(screen.queryByText(/Clipboard clears in/)).toBeNull();
  });

  it("ticks down every second from the snapshot without asking the backend again", () => {
    mount(snapshot(30));
    expect(screen.getByText("30s")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Clear now" })).toBeTruthy();

    act(() => vi.advanceTimersByTime(1000));
    expect(screen.getByText("29s")).toBeTruthy();

    act(() => vi.advanceTimersByTime(9000));
    expect(screen.getByText("20s")).toBeTruthy();
    expect(api.getWorkspace).not.toHaveBeenCalled();

    act(() => vi.advanceTimersByTime(20_000));
    expect(screen.queryByText(/Clipboard clears in/)).toBeNull();
  });

  it("counts from a newer snapshot when another copy restarts the wait", () => {
    const { client } = mount(snapshot(30, 1));
    act(() => vi.advanceTimersByTime(12_000));
    expect(screen.getByText("18s")).toBeTruthy();

    refetched(client, snapshot(30, 2));
    expect(screen.getByText("30s")).toBeTruthy();
  });

  it("goes away when the clipboard is cleared, and comes back for the next copy", () => {
    const { client } = mount(snapshot(25, 1));

    act(() => listeners.forEach((handler) => handler()));
    expect(screen.queryByText(/Clipboard clears in/)).toBeNull();

    act(() => vi.advanceTimersByTime(1000));
    refetched(client, snapshot(30, 2));
    expect(screen.getByText("30s")).toBeTruthy();
  });

  it("clears the clipboard at once with Clear now", async () => {
    mount(snapshot(25));

    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Clear now" })));

    expect(api.clearClipboardNow).toHaveBeenCalledTimes(1);
    expect(screen.queryByText(/Clipboard clears in/)).toBeNull();
    expect(screen.getByText("Clipboard cleared")).toBeTruthy();
  });
});

describe("Clear clipboard now in the command palette", () => {
  function registered(clearsIn: number | null) {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity } } });
    client.setQueryData(keys.workspace, snapshot(clearsIn));
    const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>;
    renderHook(() => useClearClipboardCommand(true), { wrapper });
    const { result } = renderHook(() => useAppCommands());
    return result.current.find((command) => command.id === "clearClipboard");
  }

  it("clears the clipboard while something keefast copied waits to be cleared", async () => {
    render(<Toaster />);
    const command = registered(20);
    expect(command).toMatchObject({ title: "Clear clipboard now", section: "App", enabled: true });

    await act(async () => command?.run());

    expect(api.clearClipboardNow).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Clipboard cleared")).toBeTruthy();
  });

  it("is greyed out while nothing waits to be cleared", () => {
    expect(registered(null)?.enabled).toBe(false);
  });
});
