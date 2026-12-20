// General Settings' Plugins section, once a Vault is unlocked: which Plugins are enabled, and the
// way to Settings → Plugins.

import { ArrowUpRight } from "lucide-react";

import { usePlugins } from "@/api/queries";
import { Button } from "@/kit";

import { SettingRow } from "../SettingsLayout";
import { anyUnlocked, type GeneralSection } from "./section";

export const plugins: GeneralSection = ({ snapshot, actions }) =>
  anyUnlocked(snapshot)
    ? {
        id: "plugins",
        name: "Plugins",
        desc: "Teach keefast kinds of data kept on Entries, such as payment cards.",
        cards: [[{ id: "plugins", search: "Plugins install enable disable remove card kfplugin", render: () => <PluginsLink onManage={() => actions.openPlugins()} /> }]],
      }
    : null;

function PluginsLink({ onManage }: { onManage: () => void }) {
  const plugins = usePlugins().data?.plugins;
  const names = plugins?.filter((plugin) => plugin.enabled).map((plugin) => plugin.name) ?? [];
  const desc = !plugins ? "" : names.length === 0 ? "None enabled" : `Enabled: ${names.join(", ")}`;
  return (
    <SettingRow label="Plugins" desc={desc}>
      <Button size="sm" onClick={onManage}>
        Manage <ArrowUpRight />
      </Button>
    </SettingRow>
  );
}
