// Small hooks the shell's parts share.

import { useEffect, useRef } from "react";

import type { Scope, VaultSummary, WorkspaceSnapshot } from "@/bindings";
import { useWorkspace } from "@/api/queries";

import { useShell } from "./state";
import { useView } from "./view";

/** Whether a dialog the backend asked for is up: a browser request, an Agent host's prompt or
 * OAuth consent, or a lock or quit waiting on unsaved changes. The screens' keys wait under it. */
export function hasPendingRequest(snapshot: WorkspaceSnapshot | undefined): boolean {
  return !!(
    snapshot?.pendingQuit ||
    snapshot?.pendingLock ||
    snapshot?.pendingPairing ||
    snapshot?.pendingAccess ||
    snapshot?.pendingLogin ||
    snapshot?.pendingAgentPrompt ||
    snapshot?.pendingAgentConsent ||
    snapshot?.pendingAgentPairingRequest
  );
}

/** Whether the screens' keys work: not under an overlay or a browser request's dialog. */
export function useKeysActive(): boolean {
  const { state } = useShell();
  const snapshot = useWorkspace().data;
  return state.overlay === null && !hasPendingRequest(snapshot);
}

export const scopeVault = (scope: Scope): number | null =>
  scope.kind === "vault" || scope.kind === "group" || scope.kind === "smartList" ? scope.vault : null;

/** The Vault the sidebar is about: the one shown, or the last shown while the list shows a tag,
 * a colour or every Vault, or else the first unlocked. */
export function useCurrentVault(): VaultSummary | undefined {
  const snapshot = useWorkspace().data;
  const view = useView();
  const { state, actions } = useShell();
  const shown = view ? scopeVault(view.scope) : null;
  useEffect(() => {
    if (shown !== null) actions.rememberVault(shown);
  }, [shown, actions]);
  const vaults = snapshot?.vaults ?? [];
  const pick = (id: number | null) => (id === null ? undefined : vaults.find((vault) => vault.id === id));
  return pick(shown) ?? pick(state.lastVault) ?? vaults.find((vault) => vault.state === "unlocked") ?? vaults[0];
}

/** Calls `onLock` when a Vault that was unlocked starts locking or locks (`vault` alone, when
 * given), so what shows a secret over the shell closes with it. */
export function useOnLock(onLock: () => void, vault?: number) {
  const snapshot = useWorkspace().data;
  const latest = useRef(onLock);
  latest.current = onLock;
  const unlocked = (snapshot?.vaults ?? [])
    .filter((summary) => summary.state === "unlocked" && (vault === undefined || summary.id === vault))
    .map((summary) => summary.id);
  const key = unlocked.join(",");
  const before = useRef<number[] | null>(null);
  useEffect(() => {
    const now = key ? key.split(",").map(Number) : [];
    if (before.current?.some((id) => !now.includes(id))) latest.current();
    if (snapshot) before.current = now;
  }, [key, snapshot]);
}
