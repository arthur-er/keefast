// General Settings' Window & startup section: Close to tray and Start on boot, whose rows have
// their own files.

import { api } from "@/api";

import { CLOSE_TO_TRAY_SEARCH, CloseToTrayRow } from "../CloseToTray";
import { START_ON_BOOT_SEARCH, StartOnBootRow } from "../StartOnBoot";
import type { GeneralSection } from "./section";

export const windowAndStartup: GeneralSection = ({ settings, change }) => ({
  id: "window",
  name: "Window & startup",
  cards: [[
    {
      id: "closeToTray",
      search: CLOSE_TO_TRAY_SEARCH,
      render: () => (
        <CloseToTrayRow
          enabled={settings.closeToTray}
          trayAvailable={settings.trayAvailable}
          // Turned on, keefast looks for a Tray again; the settings it sends next say what it found.
          onChange={(enabled) => change({ closeToTray: enabled }, () => api.setCloseToTray(enabled))}
        />
      ),
    },
    { id: "startOnBoot", search: START_ON_BOOT_SEARCH, render: () => <StartOnBootRow /> },
  ]],
});
