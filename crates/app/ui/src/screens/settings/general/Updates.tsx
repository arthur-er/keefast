// General Settings' Updates section (ADR 0014). Its rows have their own file, `../Updates.tsx`.

import { CheckForUpdatesRow, UPDATES_SEARCH, UpdateStatusRow } from "../Updates";
import type { GeneralSection } from "./section";

export const updates: GeneralSection = ({ settings }) => ({
  id: "updates",
  name: "Updates",
  cards: [[
    { id: "checkForUpdates", search: UPDATES_SEARCH, render: () => <CheckForUpdatesRow enabled={settings.checkForUpdates} /> },
    { id: "version", search: "Version update available check now install release", render: () => <UpdateStatusRow /> },
  ]],
});
