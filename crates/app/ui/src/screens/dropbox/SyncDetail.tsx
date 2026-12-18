// A Dropbox Vault's Sync status, told in full: the head of the toolbar's status popover when the
// Vault shown is in Dropbox (the prototype's `dropbox.html?variant=A&state=sync`). The word and
// dot themselves are the shell's (`shell/vaultStatus.ts`), beside the Vault in the sidebar and in
// the toolbar. When a sync fails it says why, in keefast's own words (`VaultTrouble`), and offers to
// connect Dropbox again when that is what fixes it.

import { useState } from "react";
import { CircleAlert, CloudOff, Link2, RefreshCw } from "lucide-react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { api, ApiError, errorMessage } from "@/api";
import type { SyncState, VaultSummary } from "@/bindings";
import { keys } from "@/api/queries";
import { Button, toast } from "@/kit";
import { timeAgo } from "@/lib/format";
import { useNow } from "@/lib/now";
import { cn } from "@/lib/utils";

import { syncNow } from "./sync";
import "./dropbox.css";

const SYNC: Record<SyncState, { word: string; body: string }> = {
  synced: { word: "Synced", body: "The Vault file in Dropbox has everything saved here." },
  syncing: { word: "Syncing…", body: "Checking the Vault file in Dropbox for changes, or uploading the changes saved here." },
  offline: { word: "Offline", body: "Dropbox can't be reached. Saves are kept on this machine and upload when Dropbox is back." },
  error: { word: "Sync error", body: "The last sync with the Vault file in Dropbox failed." },
};

/** Offline because no account is connected, rather than out of reach. */
const DISCONNECTED = "Dropbox isn't connected. Saves are kept on this machine and upload once you connect it again.";

export function SyncDetail({ vault }: { vault: VaultSummary }) {
  const client = useQueryClient();
  const status = useQuery({ queryKey: keys.dropbox, queryFn: api.dropboxStatus }).data;
  const account = status?.account;
  const now = useNow();
  const [connecting, setConnecting] = useState(false);
  const sync = vault.syncStatus;
  if (!sync) return null;
  const { word } = SYNC[sync];
  const disconnected = sync === "offline" && status && !account;
  const body = disconnected ? DISCONNECTED : SYNC[sync].body;
  const trouble = sync === "error" || sync === "offline" ? vault.trouble : null;
  const reconnect = !!trouble?.reconnect || !!disconnected;

  // Connecting again uploads what waited on this machine once Dropbox lets keefast in.
  const connect = () => {
    setConnecting(true);
    api
      .dropboxConnect()
      .then((connected) => toast(`Connected to Dropbox as ${connected.email || connected.name}`, { icon: "check" }))
      .catch((error) => {
        if (!(error instanceof ApiError && error.kind === "cancelled")) toast(errorMessage(error), { icon: "error" });
      })
      .finally(() => {
        setConnecting(false);
        void client.invalidateQueries({ queryKey: keys.dropbox });
      });
  };
  return (
    <div className="dbx-sync">
      <div className={cn("ttl", sync)}>
        {sync === "syncing" ? (
          <RefreshCw className="dbx-spin" />
        ) : sync === "offline" ? (
          <CloudOff />
        ) : sync === "error" ? (
          <CircleAlert />
        ) : (
          <span className="status-dot" />
        )}
        {word}
      </div>
      <p>
        {body}
        {vault.lastSynced !== null && ` Last synced ${timeAgo(vault.lastSynced, now)}.`}
      </p>
      {trouble && !disconnected && <p className="dbx-reason">{trouble.reason}</p>}
      {connecting ? (
        <div className="hstack mt-2.5">
          <span className="hint flex-1">Waiting for you to allow keefast in your browser…</span>
          <Button size="sm" onClick={() => void api.dropboxCancelConnect().catch((error) => toast(errorMessage(error), { icon: "error" }))}>
            Cancel
          </Button>
        </div>
      ) : (
        (sync === "error" || sync === "offline") && (
          <div className="hstack mt-2.5">
            {reconnect ? (
              <Button size="sm" variant="primary" onClick={connect}>
                <Link2 /> Reconnect…
              </Button>
            ) : (
              <Button size="sm" onClick={() => void syncNow()}>
                <RefreshCw /> Retry
              </Button>
            )}
            <span className="hint">keefast Merges both versions.</span>
          </div>
        )
      )}
      <div className="loc">
        <span className="k">Vault file</span>
        <span className="v mono truncate" title={vault.location.description}>
          {vault.location.description}
        </span>
        {account && (
          <>
            <span className="k">Account</span>
            <span className="v truncate">{account.email || account.name}</span>
          </>
        )}
      </div>
    </div>
  );
}
