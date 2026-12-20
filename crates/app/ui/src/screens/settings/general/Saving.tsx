// General Settings' Saving section: Autosave.

import { api } from "@/api";
import { Switch } from "@/kit";

import { SettingRow } from "../SettingsLayout";
import type { GeneralSection } from "./section";

export const saving: GeneralSection = ({ settings, change }) => ({
  id: "saving",
  name: "Saving",
  cards: [[{
    id: "autosave",
    search: "Autosave Save Vaults automatically after every change save write disk",
    render: () => (
      <SettingRow label="Autosave" desc="Save Vaults automatically after every change">
        <Switch label="Autosave" checked={settings.autosave} onCheckedChange={(enabled) => change({ autosave: enabled }, () => api.setAutosave(enabled))} />
      </SettingRow>
    ),
  }]],
});
