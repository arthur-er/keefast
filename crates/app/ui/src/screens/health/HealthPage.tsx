// A Vault's Password health: its Entries outside the Recycle Bin that reuse a password, have a
// weak or empty one, have expired or expire within 30 days, or have a Card that has expired or
// expires soon, worked out by the backend on this machine (`getVaultHealth`). A page beside the
// sidebar, laid out as the settings pages are; each Entry opens in the Vault browser, to change
// its password there. It goes when the Vault locks.

import { useEffect, useMemo } from "react";
import { ChevronRight, KeyRound, ShieldCheck } from "lucide-react";

import type { EntryId, EntrySummary, VaultId } from "@/bindings";
import { useEntries, useVaultHealth, useWorkspace } from "@/api/queries";
import { EntryIcon } from "@/kit";
import { describeExpiry } from "@/lib/format";
import { CrumbSep, Hl, SettingsLayout, type SettingsItem, type SettingsSection, VaultCrumb } from "@/screens/settings/SettingsLayout";
import { useShell } from "@/shell/state";
import { showView } from "@/shell/view";

import { entriesToCheck, HEALTH_SECTIONS, type HealthSectionId, sectionCount, sectionSets } from "./health";

import "./health.css";

export function HealthPage({ vault, section }: { vault: VaultId; section?: string }) {
  const snapshot = useWorkspace().data;
  const summary = snapshot?.vaults.find((v) => v.id === vault);
  const unlocked = summary?.state === "unlocked";
  const health = useVaultHealth(unlocked ? vault : undefined).data;
  const entries = useEntries({ scope: { kind: "vault", vault }, search: "", sort: "title", reversed: false }).data;
  const { actions } = useShell();

  // Password health goes when the Vault locks or closes, as its settings do.
  const gone = snapshot !== undefined && !unlocked;
  useEffect(() => {
    if (gone) actions.showBrowser();
  }, [gone, actions]);

  const sections = useMemo<SettingsSection[]>(() => {
    if (!health || !entries) return [];
    const byId = new Map(entries.filter((entry) => entry.vault === vault).map((entry) => [entry.id, entry]));
    const open = (entry: EntryId) => {
      actions.showBrowser();
      showView({ scope: { kind: "vault", vault }, entry: { vault, entry } });
    };
    return HEALTH_SECTIONS.map(({ id, name, desc, clear }) => {
      const sets = sectionSets(health, id);
      const cards: SettingsItem[][] = sets.map((set, index) => {
        const rows = set.flatMap((entry) => {
          const listed = byId.get(entry);
          return listed ? [entryItem(id, listed, open)] : [];
        });
        return id === "reused" ? [sharedNote(index, rows.length), ...rows] : rows;
      });
      return {
        id,
        name,
        desc,
        count: sectionCount(health, id),
        cards: cards.length > 0 ? cards : [[clearItem(id, clear)]],
      };
    });
  }, [health, entries, vault, actions]);

  if (!summary || !unlocked) return null;
  const toCheck = health ? entriesToCheck(health) : null;
  return (
    <SettingsLayout
      crumbs={
        <>
          <VaultCrumb vault={vault} name={summary.name} /> <CrumbSep /> <b>Password health</b>
        </>
      }
      searchLabel="Search Entries"
      title="Password health"
      sub={
        health && toCheck !== null ? (
          <>
            {toCheck === 0
              ? `All ${health.checked} Entries outside the Recycle Bin look fine.`
              : `${toCheck} of ${health.checked} Entries outside the Recycle Bin need a look.`}{" "}
            Checked on this device: no password leaves it, and nothing is looked up online.
          </>
        ) : (
          "Checking…"
        )
      }
      sections={sections}
      tip="Open an Entry to change its password; it leaves the list once it's fixed."
      emptyLabel="Entries"
      section={section}
    />
  );
}

/** An Entry under a section: opens it in the Vault browser. */
function entryItem(section: HealthSectionId, entry: EntrySummary, open: (entry: EntryId) => void): SettingsItem {
  const who = entry.username || entry.label;
  const expiry = describeExpiry(entry.expires, entry.expired);
  const when =
    section !== "expiring"
      ? null
      : expiry.kind === "expired"
        ? `Expired ${expiry.date}`
        : expiry.kind === "soon"
          ? `Expires ${expiry.date}, in ${expiry.days === 1 ? "1 day" : `${expiry.days} days`}`
          : null;
  const line = [when, who, entry.groupName].filter(Boolean).join(" · ");
  return {
    id: `${section}:${entry.id}`,
    search: [entry.title, entry.username, entry.label, entry.groupName].filter(Boolean).join(" "),
    render: () => (
      <button type="button" className="set-row hl-entry" onClick={() => open(entry.id)} aria-label={`Open ${entry.title}`}>
        <EntryIcon icon={entry.icon} faviconUrl={entry.faviconUrl} size={20} />
        <div className="txt">
          <div className="lbl truncate">
            <Hl>{entry.title}</Hl>
          </div>
          {line && <div className="desc truncate">{line}</div>}
        </div>
        <ChevronRight className="ico-sm subtle" />
      </button>
    ),
  };
}

/** Above a set of reused Entries: how many share the password. */
function sharedNote(index: number, count: number): SettingsItem {
  return {
    id: `reused:${index}`,
    search: "",
    render: () => (
      <div className="set-note">
        <KeyRound />
        <span>{`The same password, in ${count} Entries`}</span>
      </div>
    ),
  };
}

/** A section with nothing in it. */
function clearItem(section: HealthSectionId, text: string): SettingsItem {
  return {
    id: `${section}:clear`,
    search: "",
    render: () => (
      <div className="set-note hl-clear">
        <ShieldCheck />
        <span>{text}</span>
      </div>
    ),
  };
}
