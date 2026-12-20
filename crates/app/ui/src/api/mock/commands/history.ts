// The mock's Entry history commands: an Entry's old versions.

import type { Commands } from "@/api/backend";
import type { EntryVersion, VersionField, VersionRef } from "@/bindings";
import { command, MockError, notFound } from "../command";
import type { MockContext } from "../context";
import type { MockField } from "../data";
import { fieldViews, icon, keepHistory, now } from "../model";

/** The Entry history commands, over the mock's shared state. */
export function historyCommands(ctx: MockContext) {
  const { entryOf, edited, scheduleCopy } = ctx;

  return {
    getEntryHistory: command((id, entryId): EntryVersion[] => {
      const [, e] = entryOf(id, entryId);
      // The protected fields both have whose values differ, as the backend tells them.
      const protectedChanges = (a: MockField[], b: MockField[]) =>
        a
          .filter((field) => {
            const other = b.find((o) => o.name === field.name);
            return other !== undefined && (field.protected || other.protected) && field.value !== other.value;
          })
          .map((field) => field.name);
      const [v] = entryOf(id, entryId);
      return e.history.map((version, index) => {
        const previous = e.history[index - 1];
        return {
          index,
          modified: version.modified,
          title: version.title || "(untitled)",
          username: version.username,
          url: version.url,
          notes: version.notes,
          hasPassword: version.password !== "",
          passwordIsCurrent: version.password === e.password,
          passwordIsPrevious: previous !== undefined && version.password === previous.password,
          customFields: fieldViews(version.fields),
          tags: version.tags,
          color: version.color,
          icon: icon(v, { ...e, icon: version.icon ?? e.icon }),
          expires: version.expires === undefined ? e.expires : version.expires,
          totp: version.totp ? "set" : "none",
          attachments: version.attachments,
          protectedChangedFromPrevious: previous ? protectedChanges(version.fields, previous.fields) : [],
          protectedChangedFromCurrent: protectedChanges(version.fields, e.fields),
        };
      });
    }),
    revealVersionPassword: command((id, entryId, index) => {
      const version = entryOf(id, entryId)[1].history[index];
      if (!version) throw new MockError("notFound", "That version is no longer in the Entry's history.");
      return version.password;
    }),
    revealVersionCustomField: command((id, entryId, index, field) => {
      const value = entryOf(id, entryId)[1].history[index]?.fields[field]?.value;
      if (value === undefined) throw notFound();
      return value;
    }),
    copyVersionField: command((id, entryId, index, field: VersionField) => {
      const version = entryOf(id, entryId)[1].history[index];
      if (!version) throw new MockError("invalid", "That version is no longer in the Entry's history.");
      const text =
        field.kind === "customField" ? version.fields[field.index]?.value
        : field.kind === "password" ? version.password
        : version[field.kind];
      if (text === undefined) throw notFound();
      return scheduleCopy(text);
    }),
    // The mock keeps an old version's attachments by name: one the Entry still has shows as it is now.
    previewVersionAttachment: command((id, entryId, index, attachment) => {
      const [, e] = entryOf(id, entryId);
      const name = e.history[index]?.attachments[attachment];
      if (name === undefined) throw notFound();
      const now = e.attachments.find((a) => a.name === name);
      if (now?.image !== undefined) return { kind: "image" as const, dataUrl: now.image };
      return { kind: "text" as const, text: now?.text ?? `${name}, as it was in this version.`, cut: false };
    }),
    saveVersionAttachment: command((id, entryId, index, attachment) => {
      const name = entryOf(id, entryId)[1].history[index]?.attachments[attachment];
      if (name === undefined) throw notFound();
      return `~/Downloads/${name}`;
    }),
    deleteEntryVersions: command((id, entryId, versions: VersionRef[]) => {
      const [v, e] = entryOf(id, entryId);
      // Only the versions the user was shown: the history may have moved since.
      if (versions.some((version) => e.history[version.index]?.modified !== version.modified)) {
        throw new MockError("conflict", "The Entry's history changed since you chose. Look at it again.");
      }
      const indexes = versions.map((version) => version.index);
      e.history = e.history.filter((_, index) => !indexes.includes(index));
      edited(v);
      return null;
    }),
    restoreEntryVersion: command((id, entryId, index) => {
      const [v, e] = entryOf(id, entryId);
      const version = e.history[index];
      if (!version) throw new MockError("invalid", "That version is no longer in the Entry's history.");
      keepHistory(e);
      Object.assign(e, { ...structuredClone(version), modified: now(), attachments: e.attachments });
      edited(v);
      return null;
    }),
  } satisfies Partial<Commands>;
}
