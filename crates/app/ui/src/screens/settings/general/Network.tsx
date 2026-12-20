// General Settings' Network section: whether keefast downloads website icons, and what that
// tells the websites.

import { Shield } from "lucide-react";

import { api } from "@/api";
import { Switch } from "@/kit";

import { Hl, SettingRow } from "../SettingsLayout";
import type { GeneralSection } from "./section";

const FAVICONS_NOTE =
  "keefast then asks each Entry's website for its icon, so those websites see your IP address. Nothing goes through anyone else, and the icons are kept in memory only, never on disk.";

export const network: GeneralSection = ({ settings, change }) => ({
  id: "network",
  name: "Network",
  cards: [[
    {
      id: "favicons",
      search: "Website icons Download website icons for Entries favicon network privacy ip",
      render: () => (
        <SettingRow label="Website icons" desc="Download website icons for Entries">
          <Switch label="Website icons" checked={settings.downloadFavicons} onCheckedChange={(enabled) => change({ downloadFavicons: enabled }, () => api.setDownloadFavicons(enabled))} />
        </SettingRow>
      ),
    },
    {
      id: "faviconsNote",
      search: `privacy ip address ${FAVICONS_NOTE}`,
      render: () => (
        <div className="set-note">
          <Shield />
          <span>
            <Hl>{FAVICONS_NOTE}</Hl>
          </span>
        </div>
      ),
    },
  ]],
});
