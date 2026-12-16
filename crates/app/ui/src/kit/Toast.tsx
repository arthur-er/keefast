// `.toast`: one at a time, bottom centre, with an optional countdown bar (clipboard clearing).

import { type ReactNode, useEffect, useSyncExternalStore } from "react";
import { CircleAlert, Check as CheckIcon, ClipboardCheck, Info, type LucideIcon } from "lucide-react";

import { useSecondsLeft } from "@/lib/now";

export interface ToastOptions {
  /** A countdown, as for "clears in 30s": the seconds tick down, the bar runs down over them,
   * and the toast stays up until they are over. */
  seconds?: number;
  /** A named icon, or any Lucide icon (the prototype says "Moved to the Recycle Bin" with a bin). */
  icon?: "check" | "clipboard" | "info" | "error" | LucideIcon;
  /** How long it stays up, in ms; default 2.4 s, or the countdown's length. */
  duration?: number;
}

interface ToastState extends ToastOptions {
  id: number;
  message: ReactNode;
  /** When the countdown ends, in ms since 1970. */
  endsAt: number | null;
}

let current: ToastState | null = null;
let nextId = 1;
const subscribers = new Set<() => void>();
const notify = () => subscribers.forEach((subscriber) => subscriber());

/** Shows a toast, replacing the one up. Returns a function that hides it. */
export function toast(message: ReactNode, options: ToastOptions = {}): () => void {
  const id = nextId++;
  current = { id, message, ...options, endsAt: options.seconds ? Date.now() + options.seconds * 1000 : null };
  notify();
  return () => dismissToast(id);
}

export function dismissToast(id?: number) {
  if (id === undefined || current?.id === id) {
    current = null;
    notify();
  }
}

/** Hides the toast if it counts down, as when the clipboard it counts down to was cleared, and
 * leaves any other, such as the one saying so. */
export function dismissCountdownToast() {
  if (current && current.endsAt !== null) dismissToast(current.id);
}

function useToast() {
  return useSyncExternalStore(
    (subscriber) => {
      subscribers.add(subscriber);
      return () => subscribers.delete(subscriber);
    },
    () => current,
  );
}

const ICONS = { check: CheckIcon, clipboard: ClipboardCheck, info: Info, error: CircleAlert };

/** Where toasts show. Mount once. */
export function Toaster() {
  const shown = useToast();
  const secondsLeft = useSecondsLeft(shown?.endsAt ?? null);
  useEffect(() => {
    if (!shown) return;
    const duration = shown.duration ?? (shown.endsAt !== null ? shown.endsAt - Date.now() : 2400);
    const timer = setTimeout(() => dismissToast(shown.id), duration);
    return () => clearTimeout(timer);
  }, [shown]);
  if (!shown) return null;
  const Icon = typeof shown.icon === "string" || shown.icon === undefined ? ICONS[shown.icon ?? "check"] : shown.icon;
  return (
    <div className="toast-host" role="status" aria-live="polite">
      <div className="toast" key={shown.id}>
        <Icon className={shown.icon === "error" ? "text-danger" : undefined} />
        <span>{shown.message}</span>
        {shown.endsAt !== null && secondsLeft !== null ? (
          <>
            <span className="subtle mono">{secondsLeft}s</span>
            <div className="toast-bar" style={{ animationDuration: `${shown.seconds}s` }} />
          </>
        ) : null}
      </div>
    </div>
  );
}
