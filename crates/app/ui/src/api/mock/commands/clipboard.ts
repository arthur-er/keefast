// The mock's clipboard commands: copying, and clearing the clipboard.

import type { Commands } from "@/api/backend";
import type { CopyTarget } from "@/bindings";
import { command } from "../command";
import type { MockContext } from "../context";
import { totpCode } from "./totp";

/** The clipboard commands, over the mock's shared state. */
export function clipboardCommands(ctx: MockContext) {
  const { emit, changed, entryOf, scheduleCopy } = ctx;

  return {
    copyField: command((id, entryId, field: CopyTarget) => {
      const [, e] = entryOf(id, entryId);
      const text =
        field.kind === "username" ? e.username
        : field.kind === "password" ? e.password
        : field.kind === "url" ? e.url
        : field.kind === "totp" ? (e.totp ? totpCode(e.totp).code : "")
        : field.kind === "nextTotp" ? (e.totp ? totpCode(e.totp).next : "")
        : field.kind === "notes" ? e.notes
        : field.kind === "additionalUrl" ? (e.additionalUrls?.[field.index] ?? "")
        : (e.fields.find((f) => f.name === field.name)?.value ?? "");
      return scheduleCopy(text);
    }),
    copyText: command((text: string, _sensitive: boolean) => scheduleCopy(text)),
    clearClipboardNow: command(() => {
      clearTimeout(ctx.clipboardTimer);
      ctx.clipboardTimer = undefined;
      if (ctx.state.clipboardClearsAt !== null) {
        ctx.state.clipboardClearsAt = null;
        emit("clipboardCleared", {});
      }
      changed();
      return null;
    }),
  } satisfies Partial<Commands>;
}
