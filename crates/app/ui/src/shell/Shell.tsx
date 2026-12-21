// The app shell (Vault browser C): the sidebar, the toolbar, Merge and update notices, and the main area,
// which shows the Entry list and detail, a locked Vault's card, or a page (settings).

import { type CSSProperties, useEffect, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { FileInput, GitMerge, KeyRound, Settings2, ShieldCheck, X } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { AppSettings, PaneWidthsView } from "@/bindings";
import { keys, useSettings, useWorkspace } from "@/api/queries";
import { toast } from "@/kit";
import { useDrag } from "@/lib/drag";
import { cn } from "@/lib/utils";
import { EntryHistoryPage } from "@/screens/entry-history/EntryHistory";
import { SettingsPage } from "@/screens/settings/SettingsPage";
import { UpdateNotice } from "@/screens/updates/UpdateNotice";
import { DetailArea } from "@/screens/vault-browser/DetailArea";
import { EntryList } from "@/screens/vault-browser/EntryList";
import { LockedVault } from "@/screens/vault-browser/LockedVault";

import { useAppCommand } from "./commands";
import { scopeVault, useKeysActive } from "./hooks";
import { Sidebar } from "./Sidebar";
import { useShell } from "./state";
import { MergeNotice, Toolbar } from "./Toolbar";
import { useView } from "./view";

/** The widths Vault browser C draws, which a double-click on an edge goes back to. */
export const DEFAULT_WIDTHS: PaneWidthsView = { sidebar: 232, entryList: 360 };
const LIMITS = { sidebar: [180, 360], entryList: [260, 560] } as const;

export function Shell() {
  const widths = usePaneWidths();
  const { state } = useShell();
  useVaultSettingsCommands();
  useRememberedOrder();
  return (
    <div className="vb" style={{ "--sidebar-saved": `${widths.current.sidebar}px`, "--list-saved": `${widths.current.entryList}px` } as CSSProperties}>
      <Sidebar />
      <Edge pane="sidebar" widths={widths} />
      <div className="vb-main">
        {state.page.kind !== "browser" ? (
          <SettingsPage page={state.page} />
        ) : state.detail === "history" ? (
          // Entry history B takes the Entry list's place too: versions beside the comparison.
          <EntryHistoryPage />
        ) : (
          <>
            <Toolbar />
            <MergeNotice />
            <UpdateNotice />
            <div className="vb-panes">
              <Browser widths={widths} />
            </div>
          </>
        )}
      </div>
      <DragLabel />
    </div>
  );
}

/** What is being dragged, beside the pointer: an Entry's title, "3 Entries", or a Group's name. */
function DragLabel() {
  const drag = useDrag();
  if (!drag) return null;
  return (
    <div className="vb-drag-label" aria-hidden style={{ transform: `translate(${drag.x + 14}px, ${drag.y + 10}px)` }}>
      {drag.label}
    </div>
  );
}

/** "Open Vault settings", "Change master key and encryption…", "Merge another Vault file…" and
 * "Import credentials…" for the Vault shown: Vault settings C, whole or at the change-key, Merge or
 * import card; "Check password health"; and "Close this Vault", unlocked or locked. */
function useVaultSettingsCommands() {
  const { actions } = useShell();
  const view = useView();
  const snapshot = useWorkspace().data;
  const shown = view ? scopeVault(view.scope) : null;
  const vault = snapshot?.vaults.find((v) => v.id === shown && v.state === "unlocked");
  const active = useKeysActive();
  useAppCommand(
    {
      id: "openVaultSettings",
      title: "Open Vault settings",
      section: "Vaults",
      icon: Settings2,
      enabled: vault !== undefined,
      run: () => shown !== null && actions.openVaultSettings(shown),
    },
    active,
  );
  useAppCommand(
    {
      id: "changeVaultKey",
      title: "Change master key and encryption…",
      section: "Vaults",
      icon: KeyRound,
      enabled: vault !== undefined,
      run: () => shown !== null && actions.openVaultSettings(shown, "key"),
    },
    active,
  );
  useAppCommand(
    {
      id: "openHealth",
      title: "Check password health",
      section: "Vaults",
      icon: ShieldCheck,
      enabled: vault !== undefined,
      run: () => shown !== null && actions.openHealth(shown),
    },
    active,
  );
  useAppCommand(
    {
      id: "mergeVaultFile",
      title: "Merge another Vault file…",
      section: "Vaults",
      icon: GitMerge,
      enabled: vault !== undefined,
      run: () => shown !== null && actions.openVaultSettings(shown, "merge"),
    },
    active,
  );
  useAppCommand(
    {
      id: "importCredentials",
      title: "Import credentials…",
      section: "Vaults",
      icon: FileInput,
      enabled: vault !== undefined,
      run: () => shown !== null && actions.openVaultSettings(shown, "import"),
    },
    active,
  );
  const any = snapshot?.vaults.find((v) => v.id === shown);
  useAppCommand(
    {
      id: "closeVault",
      title: "Close this Vault",
      section: "Vaults",
      icon: X,
      enabled: any !== undefined,
      run: () => any !== undefined && void api.closeVault(any.id).catch((error: unknown) => toast(errorMessage(error), { icon: "error" })),
    },
    active,
  );
}

function Browser({ widths }: { widths: PaneWidths }) {
  const view = useView();
  const snapshot = useWorkspace().data;
  const vaultId = view ? scopeVault(view.scope) : null;
  const vault = snapshot?.vaults.find((v) => v.id === vaultId);
  if (vault && vault.state !== "unlocked") return <LockedVault key={vault.id} vault={vault} />;
  return (
    <>
      <EntryList />
      <Edge pane="entryList" widths={widths} />
      <DetailArea />
    </>
  );
}

interface PaneWidths {
  current: PaneWidthsView;
  set(widths: PaneWidthsView): void;
  /** Remembers `widths`, or the ones dragged to. */
  save(widths?: PaneWidthsView): void;
}

/** Starts the Entry list in the order the user last chose (`AppSettings.entryList`), and
 * remembers each change of it on this machine. */
function useRememberedOrder() {
  const client = useQueryClient();
  const saved = useSettings().data?.entryList;
  const { state, actions } = useShell();
  const loaded = useRef(false);
  const { sort, reversed, grouped } = state;
  // Before the saved order is applied below, so the order it replaces isn't saved over it.
  useEffect(() => {
    if (!loaded.current || !saved) return;
    if (saved.sort === sort && saved.reversed === reversed && saved.grouped === grouped) return;
    const order = { sort, reversed, grouped };
    // The backend doesn't announce it (nothing else changes), so the cache learns it here.
    client.setQueryData<AppSettings>(keys.settings, (settings) => settings && { ...settings, entryList: order });
    void api.setEntryListOrder(order);
  }, [client, saved, sort, reversed, grouped]);
  useEffect(() => {
    if (loaded.current || !saved) return;
    loaded.current = true;
    actions.setOrder(saved);
  }, [actions, saved]);
}

/** The panes' widths: the saved ones, or the ones being dragged. */
function usePaneWidths(): PaneWidths {
  const client = useQueryClient();
  const saved = useSettings().data?.paneWidths;
  const [dragged, setDragged] = useState<PaneWidthsView | null>(null);
  const current = dragged ?? saved ?? DEFAULT_WIDTHS;
  const latest = useRef(current);
  latest.current = current;
  return {
    current,
    set: setDragged,
    save: (widths = latest.current) => {
      // The backend doesn't announce new widths (nothing else changes), so the cache learns them here.
      client.setQueryData<AppSettings>(keys.settings, (settings) => settings && { ...settings, paneWidths: widths });
      setDragged(null);
      void api.setPaneWidths(widths);
    },
  };
}

function Edge({ pane, widths }: { pane: keyof PaneWidthsView; widths: PaneWidths }) {
  const [dragging, setDragging] = useState(false);
  const start = useRef<{ x: number; width: number } | null>(null);
  useEffect(() => {
    if (!dragging) return;
    const move = (event: PointerEvent) => {
      if (!start.current) return;
      const [min, max] = LIMITS[pane];
      const width = Math.round(Math.min(max, Math.max(min, start.current.width + event.clientX - start.current.x)));
      widths.set({ ...widths.current, [pane]: width });
    };
    const up = () => {
      setDragging(false);
      start.current = null;
      widths.save();
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up, { once: true });
    return () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
  });
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={pane === "sidebar" ? "Resize the sidebar" : "Resize the Entry list"}
      className={cn("vb-edge", dragging && "is-dragging")}
      style={{ left: pane === "sidebar" ? "var(--sidebar-w)" : "var(--list-w)" }}
      onPointerDown={(event) => {
        event.preventDefault();
        // From the width drawn, which a narrow window can hold under the one saved (shell.css).
        const drawn = event.currentTarget.previousElementSibling?.getBoundingClientRect().width;
        start.current = { x: event.clientX, width: drawn ?? widths.current[pane] };
        setDragging(true);
      }}
      onDoubleClick={() => {
        const reset = { ...widths.current, [pane]: DEFAULT_WIDTHS[pane] };
        widths.set(reset);
        widths.save(reset);
      }}
    />
  );
}
