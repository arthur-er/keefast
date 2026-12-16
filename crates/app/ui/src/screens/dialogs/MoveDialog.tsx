// Move to Group… and Move Group…: the Groups of the Vault, to type to narrow and pick one with the
// arrows and Enter, or a click. The keyboard's way to what dragging onto a sidebar Group does. The
// Recycle Bin isn't offered: deleting is how things get there, and Restore how they leave.

import { useMemo, useRef, useState } from "react";
import { Folder, FolderInput, Vault } from "lucide-react";

import { api, errorMessage } from "@/api";
import { useEntry, useGroups } from "@/api/queries";
import { Button, GroupIcon, Kbd, toast } from "@/kit";
import { cn } from "@/lib/utils";
import { entriesIn, groupMoveTargets, type MoveTarget, moveTargets } from "@/screens/command-palette/move";
import { moveEntriesTo } from "@/screens/vault-browser/actions";
import type { MoveOverlay } from "@/shell/state";
import { useShell } from "@/shell/state";

import { DialogFrame, Tile } from "./DialogFrame";
import { entriesCount } from "./DeleteDialog";
import { findGroup } from "./logic";

import "./dialogs.css";

export function MoveDialog({ overlay, onClose }: { overlay: MoveOverlay; onClose: () => void }) {
  const { actions } = useShell();
  const { vault, item } = overlay;
  const tree = useGroups(vault).data;
  const single = item.kind === "entries" && item.entries.length === 1 ? item.entries[0] : null;
  const entry = useEntry(single?.vault, single?.entry).data;
  const [query, setQuery] = useState("");
  const [highlighted, setHighlighted] = useState(0);
  const list = useRef<HTMLDivElement>(null);

  const moving = item.kind === "group" && tree ? findGroup(tree, item.group) : null;
  const targets = useMemo<MoveTarget[]>(() => {
    if (!tree) return [];
    const all = item.kind === "group" ? groupMoveTargets(tree, item.group) : moveTargets(tree, entry?.group ?? "");
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    return words.length ? all.filter(({ group }) => words.every((word) => group.name.toLowerCase().includes(word))) : all;
  }, [tree, item, entry?.group, query]);
  const at = Math.min(highlighted, Math.max(0, targets.length - 1));

  const pick = async (target: MoveTarget | undefined) => {
    if (!target || target.current) return;
    onClose();
    if (item.kind === "entries") return moveEntriesTo(item.entries, vault, target.group.id, target.group.name, actions);
    try {
      await api.moveGroup(vault, item.group, target.group.id);
      toast(<>Moved <b>{moving?.name ?? "the Group"}</b> to {target.group.name}</>, { icon: FolderInput });
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };

  const step = (by: number) => {
    const next = Math.max(0, Math.min(targets.length - 1, at + by));
    setHighlighted(next);
    list.current?.querySelector(`[data-index="${next}"]`)?.scrollIntoView({ block: "nearest" });
  };

  const what =
    item.kind === "group" ? (moving ? <b>{moving.name}</b> : "the Group") : single ? <b>{entry?.title ?? "the Entry"}</b> : entriesCount(item.entries.length);

  return (
    <DialogFrame
      width={440}
      tight
      lead={
        <Tile tone="accent">
          <FolderInput />
        </Tile>
      }
      title={item.kind === "group" ? "Move Group" : "Move to Group"}
      description={<>Where should {what} go?</>}
      onEscape={onClose}
      hint={
        <>
          <Kbd combo="↑" />
          <Kbd combo="↓" /> to pick, <Kbd combo="Enter" /> to move
        </>
      }
      actions={
        <Button onClick={onClose} shortcut="Esc">
          Cancel
        </Button>
      }
    >
      <label className="input mb-2">
        <input
          autoFocus
          aria-label="Find a Group"
          placeholder="Find a Group"
          value={query}
          spellCheck={false}
          autoComplete="off"
          role="combobox"
          aria-expanded
          aria-controls="move-targets"
          aria-activedescendant={targets[at] ? `move-target-${at}` : undefined}
          onChange={(event) => {
            setQuery(event.target.value);
            setHighlighted(0);
          }}
          onKeyDown={(event) => {
            if (event.key === "ArrowDown" || event.key === "ArrowUp") {
              event.preventDefault();
              step(event.key === "ArrowDown" ? 1 : -1);
            } else if (event.key === "Enter") {
              event.preventDefault();
              void pick(targets[at]);
            }
          }}
        />
      </label>
      <div ref={list} id="move-targets" className="dg-list dg-move" role="listbox" aria-label="Groups">
        {targets.length === 0 ? (
          <div className="li subtle">{tree ? "No matching Groups" : " "}</div>
        ) : (
          targets.map((target, index) => (
            <div
              key={target.group.id}
              id={`move-target-${index}`}
              data-index={index}
              role="option"
              aria-selected={index === at}
              aria-disabled={target.current}
              className={cn("li", index === at && "is-on", target.current && "is-current")}
              style={{ paddingLeft: 12 + (query ? 0 : target.depth) * 16 }}
              onMouseMove={() => setHighlighted(index)}
              onClick={() => void pick(target)}
            >
              <span className="dg-gico">{target.depth === 0 ? <Vault /> : target.group.icon ? <GroupIcon icon={target.group.icon} /> : <Folder />}</span>
              <span className="t truncate">{target.group.name}</span>
              <span className="u ml-auto">{target.current ? "Current" : entriesIn(target.group)}</span>
            </div>
          ))
        )}
      </div>
    </DialogFrame>
  );
}
