// General Settings C: the app config's machine-local preferences, on one long page with an
// "On this page" index and `/` search. Each change is kept as soon as it is made. Each section is
// a file in `general/`, listed here in the page's order.

import { useMemo } from "react";
import { CircleAlert } from "lucide-react";

import { useSettings, useWorkspace } from "@/api/queries";
import { useShell } from "@/shell/state";

import { agents } from "./general/Agents";
import { appearance } from "./general/Appearance";
import { browser } from "./general/Browser";
import { clipboard } from "./general/Clipboard";
import { dropbox } from "./general/Dropbox";
import { globalShortcuts } from "./general/GlobalShortcuts";
import { keyboardShortcuts } from "./general/KeyboardShortcuts";
import { locking } from "./general/Locking";
import { network } from "./general/Network";
import { passwordGenerator } from "./general/PasswordGenerator";
import { plugins } from "./general/Plugins";
import { saving } from "./general/Saving";
import { type GeneralSection, useChange } from "./general/section";
import { updates } from "./general/Updates";
import { windowAndStartup } from "./general/WindowAndStartup";
import { CrumbSep, SettingsLayout, type SettingsSection } from "./SettingsLayout";

/** The page's sections, in order. */
const SECTIONS: readonly GeneralSection[] = [
  appearance,
  windowAndStartup,
  globalShortcuts,
  updates,
  locking,
  clipboard,
  saving,
  passwordGenerator,
  browser,
  dropbox,
  plugins,
  agents,
  network,
  keyboardShortcuts,
];

const CONFIG_ERROR = "keefast's settings file could not be read or saved, so recent Vault files may be forgotten.";

export function GeneralSettings({ section }: { section?: string }) {
  const settings = useSettings().data;
  const snapshot = useWorkspace().data;
  const change = useChange();
  const { actions } = useShell();

  const sections = useMemo<SettingsSection[]>(() => {
    if (!settings) return [];
    const context = { settings, snapshot, change, actions };
    return SECTIONS.map((build) => build(context)).filter((built) => built !== null);
  }, [settings, snapshot, change, actions]);

  return (
    <SettingsLayout
      crumbs={
        <>
          Settings <CrumbSep /> <b>General</b>
        </>
      }
      searchLabel="Search settings"
      title="General Settings"
      sub="Kept on this machine and shared by every Vault. Each Vault's own settings live with the Vault."
      banner={
        settings?.configError ? (
          <div className="banner" role="alert" title={settings.configError}>
            <CircleAlert /> {CONFIG_ERROR}
          </div>
        ) : null
      }
      sections={sections}
      tip="Changes apply immediately."
      emptyLabel="settings"
      section={section}
    />
  );
}
