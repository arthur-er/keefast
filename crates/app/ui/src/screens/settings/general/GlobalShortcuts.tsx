// General Settings' Global shortcuts section (#212): keys that work in any app, even with
// keefast in the Tray. Show / hide keefast and Lock all Vaults are off until the user turns them
// on, with suggested keys they can change by clicking them, as keefast's own shortcuts. On
// Wayland the desktop portal decides the keys, so the row says which keys it gave; without the
// portal, a note says why there are none. Neither shortcut ever unlocks a Vault (ADR 0013).

import { useEffect, useRef, useState } from "react";
import { CircleAlert, Info } from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";

import { api, errorMessage } from "@/api";
import { keys as queryKeys } from "@/api/queries";
import type { GlobalShortcutName, GlobalShortcutStatus, GlobalShortcutSupport } from "@/bindings";
import { Kbd, Switch } from "@/kit";
import { comboFromEvent } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";

import { SettingRow } from "../SettingsLayout";
import type { GeneralSection } from "./section";

export const GLOBAL_SHORTCUTS_DESC = "Keys that work in any app, even while keefast is in the tray. Off until you turn them on.";

export const GLOBAL_SHORTCUT_TITLES: Record<GlobalShortcutName, string> = {
  showHide: "Show / hide keefast",
  lockAll: "Lock all Vaults",
};

export const GLOBAL_SHORTCUT_DESCS: Record<GlobalShortcutName, string> = {
  showHide: "Bring keefast to the front, or hide it when you're in it; locked Vaults stay locked",
  lockAll: "Lock every Vault at once, from any app",
};

/** What a settings search finds the section's rows by. */
const SEARCH = "Global shortcuts system-wide hotkey keyboard any app summon toggle tray Wayland portal";

export const globalShortcuts: GeneralSection = ({ settings }) => {
  const { support, note, shortcuts } = settings.globalShortcuts;
  return {
    id: "globalShortcuts",
    name: "Global shortcuts",
    desc: GLOBAL_SHORTCUTS_DESC,
    cards: [[
      ...(note ? [{ id: "globalShortcutsNote", search: `${SEARCH} ${note}`, render: () => <UnsupportedNote note={note} /> }] : []),
      ...shortcuts.map((shortcut) => ({
        id: `global-${shortcut.name}`,
        search: `${GLOBAL_SHORTCUT_TITLES[shortcut.name]} ${GLOBAL_SHORTCUT_DESCS[shortcut.name]} ${SEARCH}`,
        render: () => <GlobalShortcutRow shortcut={shortcut} support={support} />,
      })),
    ]],
  };
};

/** Why this desktop has no Global shortcuts, and what to do instead. */
export function UnsupportedNote({ note }: { note: string }) {
  return (
    <div className="set-note warn" role="note">
      <Info /> <span>{note}</span>
    </div>
  );
}

/** What the row says under its title: what the shortcut does, and through the portal, the keys
 * the desktop gave it. */
function describe(shortcut: GlobalShortcutStatus, support: GlobalShortcutSupport): string {
  const does = GLOBAL_SHORTCUT_DESCS[shortcut.name];
  if (support !== "portal") return does;
  if (shortcut.state === "pending") return `${does}. Waiting for your desktop to set its keys…`;
  if (shortcut.trigger) return `${does}. Your desktop gave it ${shortcut.trigger}.`;
  if (shortcut.state === "off") return `${does}. Your desktop sets the keys; keefast suggests ${shortcut.suggested}.`;
  return does;
}

/** One Global shortcut: a switch, and while it is on, its keys, which a click records anew (the
 * next keys pressed with a modifier; Escape, or a click elsewhere, gives up). A refusal, or the OS refusing it at
 * startup, shows under the row. */
export function GlobalShortcutRow({ shortcut, support }: { shortcut: GlobalShortcutStatus; support: GlobalShortcutSupport }) {
  const client = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const [recording, setRecording] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const title = GLOBAL_SHORTCUT_TITLES[shortcut.name];
  const on = shortcut.keys !== null;

  const save = async (keys: string | null) => {
    try {
      await api.setGlobalShortcut(shortcut.name, keys);
      setError(null);
      setRecording(false);
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      await client.invalidateQueries({ queryKey: queryKeys.settings });
    }
  };

  useEffect(() => {
    if (!recording) return;
    setError(null);
    // Ahead of keefast's own shortcuts: the keys pressed are the ones to record.
    const onKey = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape" && !event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey) {
        setRecording(false);
        return;
      }
      const combo = comboFromEvent(event);
      if (combo) void save(combo);
    };
    // Clicking elsewhere, such as another row's keys, gives up: one row records at a time. On
    // the click rather than the press, as giving up narrows this row's button, which can move
    // the rows below between the press and the click.
    const onClick = (event: MouseEvent) => {
      if (!(event.target instanceof Node && button.current?.contains(event.target))) setRecording(false);
    };
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("click", onClick, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("click", onClick, true);
    };
    // `save` only reads this row's shortcut, which recording doesn't change.
  }, [recording]);

  const message = error ?? (shortcut.state === "failed" ? shortcut.error : null);
  // Through the portal, the desktop decides the keys: there is nothing to record here.
  const recordable = on && support === "native";
  return (
    <div>
      <SettingRow label={title} desc={describe(shortcut, support)}>
        {recordable && (
          <button
            ref={button}
            type="button"
            className={cn("gkey", recording && "is-recording")}
            aria-label={recording ? `Press the new keys for ${title}, or Escape` : `Change the keys of ${title}`}
            title={recording ? undefined : "Change"}
            onClick={() => setRecording(!recording)}
          >
            {recording ? "Press the new keys…" : <Kbd combo={shortcut.keys!} />}
          </button>
        )}
        <Switch
          label={title}
          checked={on}
          // Where there are none, one still on can be turned off.
          disabled={support === "unsupported" && !on}
          onCheckedChange={(enabled) => void save(enabled ? shortcut.suggested : null)}
        />
      </SettingRow>
      {message && (
        <div className="set-note danger" role="alert">
          <CircleAlert /> <span>{message}</span>
        </div>
      )}
    </div>
  );
}
