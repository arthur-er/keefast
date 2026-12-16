// Files dropped on keefast's window from the desktop (crates/app/src/drops.rs). The backend
// takes the OS's drop and tells the UI the files' names and where they landed, with the drop's
// number; the UI never sees their contents, and no path of a file dropped on a zone.
//
// A part of a screen that takes dropped files is a drop zone: an element marked
// `data-drop-zone`, made with `useDropZone`. A drop goes to the zone under the point it landed
// on, if that zone accepts those files, and to no one else: the zone hands its number to the
// command that reads the files, which takes the drop once. Only a drop on no zone goes to the
// fallback, which the window as a whole sets (`setDropFallback`, in App.tsx) to open a dropped
// Vault file, Key file or Plugin package, so a file dropped on an Entry's attachments is never
// also opened.

import { useEffect, useId, useSyncExternalStore } from "react";

import { onEvent } from "@/api";
import type { DropPoint, FilesDropped } from "@/bindings";

export interface DropZone {
  /** Whether the zone takes these files, by their names: a zone for pictures turns down a PDF. */
  accepts?: (names: string[]) => boolean;
  /** Called with the drop, to hand its number to the command that reads its files. */
  onDrop: (drop: FilesDropped) => void;
}

const zones = new Map<string, DropZone>();
let fallback: ((drop: FilesDropped) => void) | null = null;
let dragging: DropPoint | null = null;
const watchers = new Set<() => void>();
let listening = false;

/** The zone element at `point`, if any: what the drop landed on, or the nearest zone around it. */
function zoneAt(point: DropPoint): string | null {
  const element = typeof document === "undefined" ? null : document.elementFromPoint(point.x, point.y);
  const zone = element?.closest<HTMLElement>("[data-drop-zone]");
  return zone?.dataset.dropZone ?? null;
}

/** Sends a drop to the zone it landed on, or else to the fallback. Returns which took it. */
export function routeDrop(drop: FilesDropped): "zone" | "fallback" | "none" {
  const id = zoneAt(drop.at);
  const zone = id === null ? undefined : zones.get(id);
  if (zone) {
    // A zone that turns these files down still keeps them from the window's fallback: they were
    // dropped on it, not on the window.
    if (zone.accepts && !zone.accepts(drop.names)) return "none";
    zone.onDrop(drop);
    return "zone";
  }
  if (id !== null) return "none";
  if (fallback) {
    fallback(drop);
    return "fallback";
  }
  return "none";
}

/** What a drop on no zone goes to: the window's own handling of dropped files. */
export function setDropFallback(handler: ((drop: FilesDropped) => void) | null): void {
  fallback = handler;
  // The window takes drops with no zone showing too.
  if (handler) listen();
}

function setDragging(point: DropPoint | null) {
  dragging = point;
  for (const watcher of watchers) watcher();
}

function listen() {
  if (listening) return;
  listening = true;
  onEvent("filesDragged", (event) => setDragging(event.at));
  onEvent("filesDropped", (drop) => {
    setDragging(null);
    routeDrop(drop);
  });
}

/** Marks an element as a drop zone. Spread `props` on it; `over` is whether files are being
 * dragged over it now, to show it takes them. */
export function useDropZone(zone: DropZone & { enabled?: boolean }): {
  props: { "data-drop-zone"?: string };
  over: boolean;
} {
  const id = useId();
  const enabled = zone.enabled ?? true;
  useEffect(() => {
    if (!enabled) return;
    listen();
    zones.set(id, zone);
    return () => {
      zones.delete(id);
    };
  });
  const over = useSyncExternalStore(
    (watch) => {
      watchers.add(watch);
      return () => watchers.delete(watch);
    },
    () => enabled && dragging !== null && zoneAt(dragging) === id,
  );
  return { props: enabled ? { "data-drop-zone": id } : {}, over };
}

/** Whether every one of `names` is a picture keefast reads QR codes from. */
export function allPictures(names: string[]): boolean {
  return names.length > 0 && names.every((name) => /\.(png|jpe?g|gif|bmp|webp)$/i.test(name));
}
