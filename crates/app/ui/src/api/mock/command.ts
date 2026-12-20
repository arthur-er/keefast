// How a mock command answers: as the generated ones do, never throwing, resolving to a
// Result, after a little latency.

import type { ApiError, ErrorKind } from "@/bindings";
import { PluginRefusal } from "./plugin-store";

type Result<T> = { status: "ok"; data: T } | { status: "error"; error: ApiError };

export class MockError extends Error {
  constructor(
    readonly kind: ErrorKind,
    message: string,
    readonly detail: string | null = null,
  ) {
    super(message);
  }
}

export const notFound = () => new MockError("notFound", "That Entry or Group no longer exists.");

/**
 * How long a command takes, in ms: a little, as IPC has, so loading states show. `?latency=300`
 * makes each command take up to that long, in any order, to shake out races with the backend.
 */
const latency = (() => {
  const asked = typeof window === "undefined" ? null : new URLSearchParams(window.location.search).get("latency");
  const most = asked ? Number(asked) : NaN;
  return Number.isFinite(most) && most > 0 ? () => Math.random() * most : () => 8;
})();

/** A command that answers like the generated ones: never throws, resolves to a Result. */
export function command<Args extends unknown[], T>(
  run: (...args: Args) => T | Promise<T>,
): (...args: Args) => Promise<Result<T>> {
  return async (...args) => {
    await new Promise((resolve) => setTimeout(resolve, latency()));
    try {
      return { status: "ok", data: await run(...args) };
    } catch (error) {
      if (error instanceof MockError) {
        return { status: "error", error: { kind: error.kind, message: error.message, detail: error.detail } };
      }
      if (error instanceof PluginRefusal) {
        return { status: "error", error: { kind: "invalid", message: error.message, detail: error.detail } };
      }
      throw error;
    }
  };
}
