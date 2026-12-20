// General Settings' Browser section: browser integration for the Companion extension, where it
// stands, and, while it is on, each unlocked Vault's Pairings.

import { useState } from "react";
import { ArrowUpRight, CircleAlert, Cloud, LoaderCircle, LockOpen, RotateCw, TriangleAlert } from "lucide-react";

import { api } from "@/api";
import type { AppSettings, VaultSummary } from "@/bindings";
import { useVaultSettings } from "@/api/queries";
import { Button, Switch } from "@/kit";

import { lastUsed, usedText } from "../pairings";
import { Hl, SettingRow } from "../SettingsLayout";
import { fail, type GeneralSection } from "./section";

export const browser: GeneralSection = ({ settings, snapshot, change, actions }) => {
  const browser = settings.browser;
  return {
    id: "browser",
    name: "Browser",
    desc: "Fill Entries in your browser with the Companion extension.",
    cards: [
      [
        {
          id: "integration",
          search: "Browser integration Let browser extensions ask keefast for Entries to fill (KeePassXC-Browser protocol) extension chrome brave edge vivaldi chromium companion keepassxc",
          render: () => (
            <SettingRow label="Browser integration" desc="Let browser extensions ask keefast for Entries to fill (KeePassXC-Browser protocol)">
              <Switch label="Browser integration" checked={browser.enabled} onCheckedChange={(enabled) => change({ browser: { ...browser, enabled } }, () => api.setBrowserIntegration(enabled))} />
            </SettingRow>
          ),
        },
        ...(browser.enabled ? [{ id: "status", search: `Browser integration status ${browser.message ?? ""}`, render: () => <BrowserStatusNote status={browser} /> }] : []),
      ],
      ...(browser.enabled
        ? [[
            { id: "pairings", search: "Pairings paired browsers Vault Default access policy", render: () => <SettingRow className="min-h-12" label="Pairings" desc="Each Vault keeps its own Pairings and Default access policy." /> },
            ...(snapshot?.vaults ?? [])
              .filter((vault) => vault.state === "unlocked")
              .map((vault) => ({
                id: `pairings-${vault.id}`,
                search: `Pairings paired browsers ${vault.name}`,
                render: () => <VaultPairings vault={vault} onManage={() => actions.openVaultSettings(vault.id, "pairings")} />,
              })),
          ]]
        : []),
    ],
  };
};

const BROWSER_COLORS: Record<string, string> = {
  Chrome: "#4285f4",
  Chromium: "#5f6368",
  Brave: "#fb542b",
  Edge: "#0c8ce9",
  Vivaldi: "#ef3939",
};

/** Where browser integration stands, from `get_settings`: set up for some browsers, none
 * found, or what failed (with a way to try again). */
function BrowserStatusNote({ status }: { status: AppSettings["browser"] }) {
  const [retrying, setRetrying] = useState(false);
  const retry = () => {
    setRetrying(true);
    // Turning it on again registers the native host again and serves the browsers.
    api.setBrowserIntegration(true).catch(fail).finally(() => setRetrying(false));
  };
  if (retrying) {
    return (
      <div className="bstatus">
        <LoaderCircle className="ico-sm set-spin" /> Setting up browsers…
      </div>
    );
  }
  if (!status.message) return null;
  if (status.error) {
    return (
      <div className="bstatus danger" role="alert">
        <CircleAlert /> {status.message}
        <Button variant="ghost" size="sm" onClick={retry}>
          <RotateCw /> Try again
        </Button>
      </div>
    );
  }
  if (status.browsers.length === 0) {
    return (
      <div className="bstatus warn">
        <TriangleAlert /> {status.message}
        <Button variant="ghost" size="sm" onClick={retry}>
          Check again
        </Button>
      </div>
    );
  }
  return (
    <div className="bstatus">
      <span className="status-dot" />
      Set up for
      {status.browsers.map((name) => (
        <span key={name} className="browser-chip">
          <span className="bi" style={{ background: BROWSER_COLORS[name] ?? "var(--fg-2)" }}>
            {name[0]}
          </span>
          {name}
        </span>
      ))}
      <Button variant="ghost" size="sm" onClick={retry}>
        <RotateCw /> Check again
      </Button>
    </div>
  );
}

/** One unlocked Vault's Pairings, when one was last used, and the way to its Vault settings. */
function VaultPairings({ vault, onManage }: { vault: VaultSummary; onManage: () => void }) {
  const pairings = useVaultSettings(vault.id).data?.pairings;
  const count = pairings?.length;
  const used = pairings && pairings.length > 0 ? ` · ${usedText(lastUsed(pairings)).text.toLowerCase()}` : "";
  return (
    <div className="pair-row">
      {vault.location.provider === "dropbox" ? <Cloud className="ico-sm" /> : <LockOpen className="ico-sm" />}
      <span className="font-medium">
        <Hl>{vault.name}</Hl>
      </span>
      <span className="muted">{count === undefined ? "" : count === 0 ? "No Pairings" : count === 1 ? "1 paired browser" : `${count} paired browsers`}{used}</span>
      <Button variant="ghost" size="sm" onClick={onManage}>
        Manage <ArrowUpRight />
      </Button>
    </div>
  );
}
