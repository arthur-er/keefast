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
} as unknown as WorkspaceSnapshot;

describe("hasPendingRequest", () => {
  it("is false with nothing waiting for an answer", () => {
    expect(hasPendingRequest(idle)).toBe(false);
    expect(hasPendingRequest(undefined)).toBe(false);
  });

  it("holds the screens' keys behind quitting with unsaved changes", () => {
    expect(hasPendingRequest({ ...idle, pendingQuit: { vaults: [{ vault: 0, vaultName: "Personal" }] } })).toBe(true);
  });
});
