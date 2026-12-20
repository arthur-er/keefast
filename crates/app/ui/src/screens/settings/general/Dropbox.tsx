// General Settings' Dropbox section, where keefast was built with Dropbox: the account Vault files
// in Dropbox are opened and synced with, connected, replaced or disconnected here.

import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { api, errorMessage } from "@/api";
import { keys, useWorkspace } from "@/api/queries";
import { Button, toast } from "@/kit";
import { disconnectConfirmation, dropboxVaults } from "@/screens/dropbox/account";
import { useShell } from "@/shell/state";

import { SettingRow } from "../SettingsLayout";
import { fail, type GeneralSection } from "./section";

export const dropbox: GeneralSection = ({ snapshot }) =>
  snapshot?.dropboxAvailable
    ? {
        id: "dropbox",
        name: "Dropbox",
        desc: "Open and sync Vault files kept in Dropbox.",
        cards: [[{ id: "account", search: "Dropbox account connect disconnect sync cloud", render: () => <DropboxAccount /> }]],
      }
    : null;

function DropboxAccount() {
  const client = useQueryClient();
  const status = useQuery({ queryKey: keys.dropbox, queryFn: api.dropboxStatus });
  const open = dropboxVaults(useWorkspace().data?.vaults ?? []);
  const { actions } = useShell();
  const [connecting, setConnecting] = useState(false);
  const refresh = () => client.invalidateQueries({ queryKey: keys.dropbox });
  const account = status.data?.account;

  // Another account replaces the one connected only once Dropbox lets it in.
  const connect = (another = false) => {
    setConnecting(true);
    (another ? api.dropboxConnectAnother() : api.dropboxConnect())
      .then((connected) => toast(`Connected to Dropbox as ${connected.name}`, { icon: "check" }))
      .catch((error) => {
        if ((error as { kind?: string }).kind !== "cancelled") fail(error);
      })
      .finally(() => {
        setConnecting(false);
        void refresh();
      });
  };
  const disconnect = () =>
    actions.confirm({
      ...disconnectConfirmation(open),
      confirmLabel: "Disconnect",
      danger: true,
      onConfirm: () => api.dropboxDisconnect().then(refresh, (error) => void fail(error)),
    });

  if (connecting || status.data?.connecting) {
    return (
      <SettingRow label="Dropbox account" desc="Waiting for you to allow keefast in your browser…">
        <Button size="sm" variant="ghost" onClick={() => void api.dropboxReopenConnectPage().catch(fail)}>
          Open the page again
        </Button>
        <Button size="sm" onClick={() => void api.dropboxCancelConnect().catch(fail)}>
          Cancel
        </Button>
      </SettingRow>
    );
  }
  if (status.error) {
    return (
      <SettingRow label="Dropbox account" desc={<span className="text-danger">{errorMessage(status.error)}</span>}>
        <Button size="sm" onClick={() => void refresh()}>
          Try again
        </Button>
      </SettingRow>
    );
  }
  if (!status.data) return <SettingRow label="Dropbox account" desc="Checking…" />;
  return account ? (
    <SettingRow label="Dropbox account" desc={`Connected as ${account.name} · ${account.email}`}>
      <Button size="sm" variant="ghost" onClick={() => connect(true)}>
        Use another account…
      </Button>
      <Button size="sm" onClick={disconnect}>
        Disconnect
      </Button>
    </SettingRow>
  ) : (
    <SettingRow label="Dropbox account" desc="Not connected. Connect it to open Vault files kept in Dropbox.">
      <Button size="sm" onClick={() => connect()}>
        Connect…
      </Button>
    </SettingRow>
  );
}
