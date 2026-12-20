// General Settings' Locking section: when unlocked Vaults lock themselves, and whether the Key
// file that last unlocked each Vault file is offered again.

import { api } from "@/api";
import { Switch } from "@/kit";

import { SettingRow } from "../SettingsLayout";
import { WaitPicker } from "../WaitPicker";
import { IDLE_LOCK_WAITS } from "../waits";
import type { GeneralSection } from "./section";

export const locking: GeneralSection = ({ settings, change }) => ({
  id: "locking",
  name: "Locking",
  desc: "When unlocked Vaults lock themselves.",
  cards: [[
    {
      id: "idle",
      search: "Lock when idle Lock every Vault after this long without input timeout auto-lock inactivity",
      render: () => (
        <SettingRow label="Lock when idle" desc="Lock every Vault after this long without input">
          <WaitPicker label="Lock after" offered={IDLE_LOCK_WAITS} value={settings.idleLockSeconds} onChange={(seconds) => change({ idleLockSeconds: seconds }, () => api.setIdleLockAfter(seconds))} />
        </SettingRow>
      ),
    },
    {
      id: "osLock",
      search: "Lock with the screen Lock every Vault when the screen locks or the computer sleeps sleep suspend",
      render: () => (
        <SettingRow label="Lock with the screen" desc="Lock every Vault when the screen locks or the computer sleeps">
          <Switch label="Lock with the screen" checked={settings.lockOnOsLock} onCheckedChange={(enabled) => change({ lockOnOsLock: enabled }, () => api.setLockOnOsLock(enabled))} />
        </SettingRow>
      ),
    },
    {
      id: "rememberKeyFiles",
      search: "Remember Key files Offer the Key file that last unlocked each Vault file again keyfile forget",
      render: () => (
        <SettingRow label="Remember Key files" desc="Offer the Key file that last unlocked each Vault file again. Only where it is is kept, never what it holds">
          <Switch
            label="Remember Key files"
            checked={settings.rememberKeyFiles}
            onCheckedChange={(enabled) => change({ rememberKeyFiles: enabled }, () => api.setRememberKeyFiles(enabled))}
          />
        </SettingRow>
      ),
    },
  ]],
});
