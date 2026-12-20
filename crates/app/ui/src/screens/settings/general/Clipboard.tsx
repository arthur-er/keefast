// General Settings' Clipboard section: how long a copied username or password stays.

import { api } from "@/api";

import { SettingRow } from "../SettingsLayout";
import { WaitPicker } from "../WaitPicker";
import { CLIPBOARD_WAITS } from "../waits";
import type { GeneralSection } from "./section";

export const clipboard: GeneralSection = ({ settings, change }) => ({
  id: "clipboard",
  name: "Clipboard",
  cards: [[{
    id: "clear",
    search: "Clear clipboard Clear copied usernames and passwords after this long copy paste",
    render: () => (
      <SettingRow label="Clear clipboard" desc="Clear copied usernames and passwords after this long">
        <WaitPicker label="Clear after" offered={CLIPBOARD_WAITS} value={settings.clipboardClearSeconds} onChange={(seconds) => change({ clipboardClearSeconds: seconds }, () => api.setClipboardClearAfter(seconds))} />
      </SettingRow>
    ),
  }]],
});
