import { describe, expect, it } from "vitest";

import type { WorkspaceSnapshot } from "@/bindings";

import { hasPendingRequest } from "./hooks";

const idle = {
  pendingQuit: null,
  pendingLock: null,
  pendingPairing: null,
  pendingAccess: null,
  pendingLogin: null,
  pendingAgentPrompt: null,
  pendingAgentConsent: null,
  pendingAgentPairingRequest: null,
} as unknown as WorkspaceSnapshot;

describe("hasPendingRequest", () => {
  it("is false with nothing waiting for an answer", () => {
    expect(hasPendingRequest(idle)).toBe(false);
    expect(hasPendingRequest(undefined)).toBe(false);
  });

  it("holds the screens' keys behind an MCP client's OAuth consent", () => {
    const consent = { id: "c1", host: "h1", client: "Executor" } as unknown as WorkspaceSnapshot["pendingAgentConsent"];
    expect(hasPendingRequest({ ...idle, pendingAgentConsent: consent })).toBe(true);
  });

  it("holds the screens' keys behind a tool's pairing request", () => {
    const request = { id: "r1", host: "h1", code: "ABCD-EFGH" } as unknown as WorkspaceSnapshot["pendingAgentPairingRequest"];
    expect(hasPendingRequest({ ...idle, pendingAgentPairingRequest: request })).toBe(true);
  });

  it("holds the screens' keys behind quitting with unsaved changes", () => {
    expect(hasPendingRequest({ ...idle, pendingQuit: { vaults: [{ vault: 0, vaultName: "Personal" }], draft: null } })).toBe(true);
    expect(hasPendingRequest({ ...idle, pendingQuit: { vaults: [], draft: "GitHub" } })).toBe(true);
  });
});
