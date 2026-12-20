// Moving Entries and Groups by dragging them inside the window: Entries from the Entry list onto
// a Group or the Recycle Bin in the sidebar, and a Group onto another. Pointer events carry the
// drag, not HTML5 drag-and-drop: on Windows, Tauri's handler for files dropped on the window
// (`dragDropEnabled`, crates/app/src/drops.rs) takes WebView2's drag-and-drop, so a page's
// `draggable` never reaches a drop there (ADR 0008, Update 2026-12-20). What is dragged stays in
// this module's memory and never leaves the window.
//
// A press on a drag source becomes a drag once the pointer moves a few pixels with the button
// held, so a plain click still selects. The source then captures the pointer, and the drag target
// under it, an element marked `data-drag-target` by `useDragTarget`, shows it takes the drop.
// Letting go drops there; Escape, the window losing the pointer, or the source going away (a
// Vault locking mid-drag) puts nothing anywhere. The click the browser fires after a drag is
// swallowed, so it doesn't select the row it ends on. Near the top or bottom edge of a list that
// scrolls, such as a long Group tree, the list scrolls, as the webview's own drags do.

import { type DragEvent, type PointerEvent, useEffect, useId, useRef, useSyncExternalStore } from "react";

import type { EntryKey, GroupId } from "@/bindings";

/** What is being dragged, with the words the pointer shows beside it. */
export type Dragged =
  | { kind: "entries"; entries: EntryKey[]; label: string }
  | {
      kind: "group";
      vault: number;
      group: GroupId;
      /** The Group and every Group inside it: it can't move into any of them. */
      within: GroupId[];
      label: string;
    };

export interface DragTarget {
  onDrop: (dragged: Dragged) => void;
}

/** How far, in px, the pointer moves with the button held before a press becomes a drag. */
const THRESHOLD = 4;
/** How near, in px, the pointer comes to a scrolling list's top or bottom before it scrolls. */
const EDGE = 32;
/** How far, in px, a list scrolls each frame with the pointer at its very edge. */
const SPEED = 12;

interface Drag {
  dragged: Dragged;
  x: number;
  y: number;
  /** The target under the pointer, by its id. */
  over: string | null;
}

const targets = new Map<string, DragTarget>();
let current: Drag | null = null;
const watchers = new Set<() => void>();
/** The animation frame that scrolls a list under the pointer, while dragging. */
let frame = 0;

function subscribe(watch: () => void) {
  watchers.add(watch);
  return () => {
    watchers.delete(watch);
  };
}

function update(next: Drag | null) {
  current = next;
  document.documentElement.classList.toggle("is-dragging", next !== null);
  if (next && !frame && typeof requestAnimationFrame === "function") frame = requestAnimationFrame(autoscroll);
  if (!next && frame) {
    cancelAnimationFrame(frame);
    frame = 0;
  }
  for (const watcher of watchers) watcher();
}

function elementAt(x: number, y: number): Element | null {
  return typeof document.elementFromPoint === "function" ? document.elementFromPoint(x, y) : null;
}

/** The target at a point in the window, or the nearest one around what is there. */
function targetAt(x: number, y: number): string | null {
  return elementAt(x, y)?.closest<HTMLElement>("[data-drag-target]")?.dataset.dragTarget ?? null;
}

/** The list around `element` that scrolls up and down and has more to show, if any. */
function scrollerAround(element: Element | null): HTMLElement | null {
  for (let node = element; node; node = node.parentElement) {
    if (!(node instanceof HTMLElement) || node.scrollHeight <= node.clientHeight) continue;
    const { overflowY } = getComputedStyle(node);
    if (overflowY === "auto" || overflowY === "scroll") return node;
  }
  return null;
}

/** Each frame of a drag: scrolls the list under the pointer when it is near its top or bottom,
 * faster nearer the edge, and finds the target that scrolled under the pointer. */
function autoscroll() {
  frame = 0;
  if (!current) return;
  const { x, y } = current;
  const list = scrollerAround(elementAt(x, y));
  if (list) {
    const { top, bottom } = list.getBoundingClientRect();
    const near = y < top + EDGE ? -(top + EDGE - y) : y > bottom - EDGE ? y - (bottom - EDGE) : 0;
    const before = list.scrollTop;
    if (near) list.scrollTop += Math.round((Math.min(Math.abs(near), EDGE) / EDGE) * SPEED) * Math.sign(near);
    if (list.scrollTop !== before) {
      const over = targetAt(x, y);
      if (over !== current.over) update({ ...current, over });
    }
  }
  if (current && !frame) frame = requestAnimationFrame(autoscroll);
}

/** Swallows the click the browser fires on letting go, which would otherwise select the row the
 * press began on. It comes in the same task as the pointerup, if it comes at all. */
function swallowClick() {
  const swallow = (event: MouseEvent) => {
    event.preventDefault();
    event.stopPropagation();
  };
  window.addEventListener("click", swallow, { capture: true, once: true });
  setTimeout(() => window.removeEventListener("click", swallow, { capture: true }), 0);
}

/** Makes an element a drag source: spread the returned handlers on it. `start` says what a drag
 * from it carries, read when the drag begins (after the press has selected or marked), or `null`
 * for nothing to drag. */
export function useDragSource(start: () => Dragged | null): {
  onPointerDown: (event: PointerEvent<HTMLElement>) => void;
  onDragStart: (event: DragEvent<HTMLElement>) => void;
} {
  const latest = useRef(start);
  useEffect(() => {
    latest.current = start;
  });
  // The press or drag under way from this source, to end it if the source goes away mid-drag:
  // otherwise its listeners and the grabbing cursor would stay until the button comes up.
  const pressed = useRef<(() => void) | null>(null);
  useEffect(() => () => pressed.current?.(), []);
  return {
    onPointerDown: (event) => {
      if (event.button !== 0 || current) return;
      const source = event.currentTarget;
      const { pointerId, clientX: fromX, clientY: fromY } = event;
      let phase: "pressed" | "dragging" | "cancelled" = "pressed";

      const stop = () => {
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
        window.removeEventListener("pointercancel", cancel);
        window.removeEventListener("keydown", key, { capture: true });
        window.removeEventListener("blur", cancel);
        pressed.current = null;
        if (source.hasPointerCapture?.(pointerId)) source.releasePointerCapture(pointerId);
      };
      const move = (event: globalThis.PointerEvent) => {
        if (event.pointerId !== pointerId || phase === "cancelled") return;
        if (phase === "pressed") {
          if (Math.hypot(event.clientX - fromX, event.clientY - fromY) < THRESHOLD) return;
          const dragged = latest.current();
          if (!dragged) return stop();
          phase = "dragging";
          try {
            source.setPointerCapture?.(pointerId);
          } catch {
            // The pointer is already up: the pointerup that follows ends the drag.
          }
          update({ dragged, x: event.clientX, y: event.clientY, over: null });
        }
        if (current) update({ ...current, x: event.clientX, y: event.clientY, over: targetAt(event.clientX, event.clientY) });
      };
      const up = (event: globalThis.PointerEvent) => {
        if (event.pointerId !== pointerId) return;
        stop();
        if (phase === "pressed") return;
        swallowClick();
        if (phase !== "dragging" || !current) return;
        const { dragged, over } = current;
        update(null);
        const target = over === null ? undefined : targets.get(over);
        target?.onDrop(dragged);
      };
      const cancel = () => {
        stop();
        if (phase === "dragging") update(null);
      };
      // Escape puts the drag down where it began. The button is still held, so the click that
      // follows letting go is swallowed too; no other Escape handler hears this one.
      const key = (event: KeyboardEvent) => {
        if (event.key !== "Escape" || phase !== "dragging") return;
        event.preventDefault();
        event.stopImmediatePropagation();
        phase = "cancelled";
        update(null);
      };

      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
      window.addEventListener("pointercancel", cancel);
      window.addEventListener("keydown", key, { capture: true });
      window.addEventListener("blur", cancel);
      pressed.current = cancel;
    },
    // A picture or a link in the source would start the webview's own drag, which takes the
    // pointer away (and on Windows, goes to Tauri's handler for dropped files).
    onDragStart: (event) => event.preventDefault(),
  };
}

/** Marks an element as a drag target. Spread `props` on it; `over` is whether something is
 * being dragged over it now, to show it takes the drop. */
export function useDragTarget(target: DragTarget): {
  props: { "data-drag-target": string };
  over: boolean;
} {
  const id = useId();
  useEffect(() => {
    targets.set(id, target);
    return () => {
      targets.delete(id);
    };
  });
  const over = useSyncExternalStore(subscribe, () => current?.over === id);
  return { props: { "data-drag-target": id }, over };
}

/** What is being dragged now, with where the pointer is, or `null`. */
export function useDrag(): { label: string; x: number; y: number } | null {
  const drag = useSyncExternalStore(subscribe, () => current);
  return drag && { label: drag.dragged.label, x: drag.x, y: drag.y };
}
