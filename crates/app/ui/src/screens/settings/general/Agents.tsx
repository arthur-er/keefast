// General Settings' Agents section, once a Vault is unlocked: the Agent hosts this desktop is an
// Approver for, and the way to manage them.

import { ArrowUpRight } from "lucide-react";

import { useAgentHosts } from "@/api/queries";
import { Button } from "@/kit";

import { SettingRow } from "../SettingsLayout";
import { anyUnlocked, type GeneralSection } from "./section";

export const agents: GeneralSection = ({ snapshot, actions }) =>
  anyUnlocked(snapshot)
    ? {
        id: "agents",
        name: "Agents",
        desc: "Answer the prompts of keefast Headless hosts that serve your Vaults to AI Agents.",
        cards: [[{ id: "agentHosts", search: "Agent hosts Approver Headless host prompts pair keefast-agent", render: () => <AgentHostsLink onManage={() => actions.openAgentHosts()} /> }]],
      }
    : null;

function AgentHostsLink({ onManage }: { onManage: () => void }) {
  const hosts = useAgentHosts().data;
  const connected = hosts?.filter((host) => host.state === "connected").length ?? 0;
  const desc = !hosts
    ? ""
    : hosts.length === 0
      ? "This desktop isn't an Approver for any Agent host"
      : `${hosts.length} ${hosts.length === 1 ? "host" : "hosts"}, ${connected} connected`;
  return (
    <SettingRow label="Agent hosts" desc={desc}>
      <Button size="sm" onClick={onManage}>
        Manage <ArrowUpRight />
      </Button>
    </SettingRow>
  );
}
