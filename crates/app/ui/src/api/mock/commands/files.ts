// The mock's file commands: attachments, and files dropped on the window.

import type { Commands } from "@/api/backend";
import { command, notFound } from "../command";
import type { MockContext } from "../context";
import type { MockAttachment } from "../data";
import { keepHistory } from "../model";

/** The file commands, over the mock's shared state. */
export function fileCommands(ctx: MockContext) {
  const { emit, entryOf, edited, takeDrop } = ctx;

  // Files staged for a New Entry, by number.
  const staged = new Map<number, MockAttachment>();

  function stage(names: string[]) {
    return {
      staged: names.map((name) => {
        const id = ctx.state.nextId++;
        const attachment: MockAttachment = { name, text: `Attached in the mock backend: ${name}.`, size: 1024 + name.length * 97 };
        staged.set(id, attachment);
        return { id, name, size: attachment.size };
      }),
      errors: [],
    };
  }

  return {
    stageAttachments: command(() => stage(["recovery-codes.txt"])),
    stageDroppedFiles: command((drop: number) => stage(takeDrop(drop))),
    // Files dropped on the window as a whole, sorted as the backend sorts them: a Vault file is
    // offered as a launch's is, with the Key file dropped with it; else a Key file or a Plugin
    // package goes to the window.
    openDroppedFiles: command((drop: number) => {
      const path = (name: string | undefined) => (name === undefined ? null : `/home/me/Downloads/${name}`);
      const names = takeDrop(drop);
      const ends = (end: string) => (name: string) => name.toLowerCase().endsWith(end);
      const vaultFile = path(names.find(ends(".kdbx")));
      const pluginPackage = path(names.find(ends(".kfplugin")));
      const keyFile = path(names.find((name) => !ends(".kdbx")(name) && !ends(".kfplugin")(name)));
      if (vaultFile) {
        ctx.state.launch = { vaultFile: { provider: "local", path: vaultFile }, keyFile, number: ctx.state.launch.number + 1 };
        emit("launched", {});
      } else if (keyFile || pluginPackage) {
        emit("filesOffered", { keyFile, pluginPackage });
      }
      return null;
    }),
    attachStaged: command((id, entryId, ids: number[]) => {
      const [v, e] = entryOf(id, entryId);
      const taken = ids.flatMap((n) => {
        const attachment = staged.get(n);
        staged.delete(n);
        return attachment ? [attachment] : [];
      });
      if (taken.length === 0) return { added: [], errors: [] };
      keepHistory(e);
      const added = taken.map((attachment) => {
        let name = attachment.name;
        for (let n = 2; e.attachments.some((a) => a.name === name); n++) name = attachment.name.replace(/(\.[^.]*)?$/, ` (${n})$1`);
        e.attachments.push({ ...attachment, name });
        return name;
      });
      edited(v);
      return { added, errors: [] };
    }),
    discardStaged: command((ids: number[]) => {
      for (const n of ids) staged.delete(n);
      return null;
    }),
    addAttachments: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      let name = "notes.txt";
      for (let n = 2; e.attachments.some((a) => a.name === name); n++) name = `notes (${n}).txt`;
      keepHistory(e);
      e.attachments.push({ name, text: "Attached in the mock backend.", size: 29 });
      edited(v);
      return { added: [name], errors: [] };
    }),
    removeAttachment: command((id, entryId, index) => {
      const [v, e] = entryOf(id, entryId);
      if (!e.attachments[index]) throw notFound();
      keepHistory(e);
      e.attachments.splice(index, 1);
      edited(v);
      return null;
    }),
    previewAttachment: command((id, entryId, index) => {
      const attachment = entryOf(id, entryId)[1].attachments[index];
      if (!attachment) throw notFound();
      if (attachment.text !== undefined) return { kind: "text" as const, text: attachment.text, cut: false };
      if (attachment.image !== undefined) return { kind: "image" as const, dataUrl: attachment.image };
      return { kind: "none" as const };
    }),
    saveAttachment: command((id, entryId, index) => {
      const attachment = entryOf(id, entryId)[1].attachments[index];
      if (!attachment) throw notFound();
      return `~/Downloads/${attachment.name}`;
    }),
  } satisfies Partial<Commands>;
}
