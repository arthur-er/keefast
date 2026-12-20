// The mock's Entry commands: listing and searching Entries, reading and editing one, and
// changing many at once.

import type { Commands } from "@/api/backend";
import type {
  EntryDetail,
  EntryInput,
  EntryLink,
  EntryQuery,
  EntrySummary,
  PaletteMatch,
  PaletteMatches,
  Scope,
} from "@/bindings";
import { command, MockError, notFound } from "../command";
import type { MockContext } from "../context";
import type { MockEntry, MockGroup, MockVault } from "../data";
import { descendants, fieldViews, group, groupHidingFromBrowsers, icon, inBin, keepHistory, monogram, now, onList } from "../model";
import { facetsOf, listLabel } from "../plugins";
import { parseQuery, type Searchable, searchEntry } from "../search";
import { estimateStrength } from "./generator";

/** Moves an Entry, remembering where it was as KDBX 4.1's `PreviousParentGroup` does. */
function moveTo(e: MockEntry, to: string) {
  e.previousGroup = e.group;
  e.group = to;
}

/** Moves an Entry out of the Recycle Bin, to the Group it was deleted from when that is still
 * outside it, or the Vault's top Group, as the real backend does; returns where. */
function restoreEntryIn(v: MockVault, e: MockEntry): string {
  if (!inBin(v, e.group)) throw new MockError("invalid", "The Entry is no longer in the Recycle Bin.");
  const top = v.groups.find((g) => g.parent === null)!.id;
  const back =
    e.group === v.recycleBin && e.previousGroup && v.groups.some((g) => g.id === e.previousGroup) && !inBin(v, e.previousGroup)
      ? e.previousGroup
      : top;
  moveTo(e, back);
  return back;
}

/** What the search looks at of an Entry. */
function searchable(v: MockVault, e: MockEntry): Searchable {
  return { ...e, hasTotp: e.totp !== null, expired: e.expires !== null && e.expires <= now(), group: group(v, e.group).name };
}

function groupPath(v: MockVault, groupId: string): string[] {
  const path: string[] = [];
  for (let g: MockGroup | undefined = group(v, groupId); g; g = v.groups.find((x) => x.id === g!.parent)) {
    path.unshift(g.name);
  }
  return path;
}

/** Each word in `name` as typed, scored about as the backend scores a title. */
function nameMatch(name: string, words: string[]): PaletteMatch | null {
  const lower = name.toLowerCase();
  let score = 0;
  const positions: number[] = [];
  for (const word of words) {
    const at = lower.indexOf(word);
    if (at < 0) return null;
    score += at === 0 ? 33 : /[\p{L}\p{N}]/u.test(lower[at - 1]!) ? 31 : 32;
    for (let i = at; i < at + word.length; i++) positions.push(i);
  }
  return { score, positions: [...new Set(positions)].sort((a, b) => a - b) };
}

function sortKey(e: MockEntry, sort: EntryQuery["sort"]): string | number {
  switch (sort) {
    case "title":
      return e.title.toLowerCase() || "￿";
    case "username":
      return e.username.toLowerCase() || "￿";
    case "url":
      return e.url.toLowerCase() || "￿";
    case "created":
      return -e.created;
    case "modified":
      return -e.modified;
  }
}

function fieldsFrom(input: EntryInput, current: MockEntry | null): Partial<MockEntry> {
  const fields = input.customFields.map((f) => {
    const kept = f.original !== null ? current?.fields[f.original] : undefined;
    if (f.value === null && f.original !== null && !kept) throw notFound();
    if (!f.name.trim()) throw new MockError("invalid", "Give every custom field a name.");
    return { name: f.name.trim(), value: f.value ?? kept?.value ?? "", protected: f.protected };
  });
  const names = fields.map((f) => f.name);
  if (new Set(names).size !== names.length || names.some((n) => ["Title", "UserName", "Password", "URL", "Notes"].includes(n))) {
    throw new MockError(
      "invalid",
      "Each field needs a name of its own, other than Title, UserName, Password, URL or Notes.",
    );
  }
  let expires: number | null = null;
  if (input.expires !== null) {
    const parsed = /^\d{4}-\d{2}-\d{2}$/.test(input.expires.trim()) ? Date.parse(`${input.expires.trim()}T00:00:00Z`) : NaN;
    if (Number.isNaN(parsed)) throw new MockError("invalid", "Type the expiry date as YYYY-MM-DD, such as 2027-01-31.");
    expires = parsed / 1000;
  }
  return {
    title: input.title,
    username: input.username,
    password: input.password ?? current?.password ?? "",
    url: input.url,
    notes: input.notes,
    fields,
    tags: input.tags.flatMap((t) => t.split(/[,;]/)).map((t) => t.trim()).filter(Boolean),
    color: input.color,
    icon: input.icon,
    expires,
  };
}

/** The Entry commands, over the mock's shared state. */
export function entryCommands(ctx: MockContext) {
  const { vault, entryOf, edited, readable } = ctx;

  function summary(v: MockVault, e: MockEntry): EntrySummary {
    return {
      vault: v.id,
      id: e.id,
      title: e.title.trim() || "(untitled)",
      username: e.username,
      label: null,
      url: e.url,
      tags: e.tags,
      color: e.color,
      icon: icon(v, e),
      faviconUrl: ctx.state.settings.downloadFavicons ? monogram(e) : null,
      expires: e.expires,
      expired: e.expires !== null && e.expires <= now(),
      created: e.created,
      modified: e.modified,
      hasPassword: e.password !== "",
      hasTotp: e.totp !== null,
      attachmentCount: e.attachments.length,
      group: e.group,
      groupName: group(v, e.group).name,
      vaultName: v.name,
      inRecycleBin: inBin(v, e.group),
      hits: null,
    };
  }

  /** The summary with the subtitle a Plugin derives when the Entry has no username. */
  async function labelled(s: EntrySummary, e: MockEntry): Promise<EntrySummary> {
    return s.username !== "" ? s : { ...s, label: await listLabel(e.fields, ctx.plugins.runs) };
  }

  function scoped(scope: Scope): [MockVault, MockEntry][] {
    const outsideBin = (v: MockVault) =>
      v.entries.filter((e) => !inBin(v, e.group)).map((e) => [v, e] as [MockVault, MockEntry]);
    switch (scope.kind) {
      case "allVaults":
        return readable().flatMap(outsideBin);
      case "vault":
        return readable()
          .filter((v) => v.id === scope.vault)
          .flatMap(outsideBin);
      case "group":
        return readable()
          .filter((v) => v.id === scope.vault)
          .flatMap((v) => {
            const below = descendants(v, scope.group);
            return v.entries.filter((e) => below.has(e.group)).map((e) => [v, e] as [MockVault, MockEntry]);
          });
      case "smartList":
        return readable()
          .filter((v) => v.id === scope.vault)
          .flatMap(outsideBin)
          .filter(([, e]) => onList(scope.list, e));
      case "tag":
        return readable().flatMap(outsideBin).filter(([, e]) => e.tags.includes(scope.tag));
      case "color":
        return readable().flatMap(outsideBin).filter(([, e]) => e.color === scope.color);
    }
  }

  /** Deletes an Entry: to the Recycle Bin, or for good when it is in it or there is none. */
  function removeEntry(v: MockVault, e: MockEntry) {
    if (v.recycleBin && v.recycleBinEnabled && !inBin(v, e.group)) moveTo(e, v.recycleBin);
    else v.entries = v.entries.filter((x) => x !== e);
    if (ctx.state.view.entry?.entry === e.id) ctx.state.view = { ...ctx.state.view, entry: null };
  }

  /** Runs `change` on each Entry, as one edit of each Vault it changed; those it can't find, or
   * that `change` turns down, are skipped. */
  function eachEntry(
    keys: { vault: number; entry: string }[],
    change: (v: MockVault, e: MockEntry) => boolean,
  ): { done: { vault: number; entry: string }[]; skipped: { vault: number; entry: string }[] } {
    const done: { vault: number; entry: string }[] = [];
    const skipped: { vault: number; entry: string }[] = [];
    const touched = new Set<MockVault>();
    for (const key of keys) {
      const v = ctx.state.vaults.find((x) => x.id === key.vault && !x.locked);
      const e = v?.entries.find((x) => x.id === key.entry);
      let ok = false;
      try {
        ok = !!v && !!e && change(v, e);
      } catch {
        ok = false;
      }
      if (ok && v) {
        done.push(key);
        touched.add(v);
      } else skipped.push(key);
    }
    touched.forEach((v) => edited(v));
    return { done, skipped };
  }

  return {
    listEntries: command(async (query: EntryQuery) => {
      const terms = parseQuery(query.search);
      // Recently modified is newest first, whatever the sort.
      const recent = query.scope.kind === "smartList" && query.scope.list === "recentlyModified";
      const sort = recent ? "modified" : query.sort;
      const reversed = !recent && query.reversed;
      const listed = scoped(query.scope)
        .map(([v, e]) => ({ v, e, found: searchEntry(searchable(v, e), terms) }))
        .filter((x): x is { v: MockVault; e: MockEntry; found: NonNullable<ReturnType<typeof searchEntry>> } => x.found !== null)
        .sort((a, b) => {
          if (b.found.score !== a.found.score) return b.found.score - a.found.score;
          const [ka, kb] = [sortKey(a.e, sort), sortKey(b.e, sort)];
          // Entries without the value stay last either way round.
          const [ea, eb] = [ka === "\uffff", kb === "\uffff"];
          if (ea !== eb) return ea ? 1 : -1;
          const order = ka < kb ? -1 : ka > kb ? 1 : 0;
          return reversed ? -order : order;
        })
        .map(({ v, e, found }) => labelled({ ...summary(v, e), hits: terms.length ? found.hits : null }, e));
      return Promise.all(listed);
    }),
    // A stand-in for the backend's fuzzy matching: each word must be in the name as typed.
    searchPalette: command(async (search: string, names: string[]): Promise<PaletteMatches> => {
      const terms = parseQuery(search);
      // Commands match only words: a query with operators is for Entries.
      const words = terms.every((term) => term.kind === "word" && !term.negated && term.only === null) ? terms.map((term) => (term.kind === "word" ? term.word : "")) : null;
      const all = scoped({ kind: "allVaults" })
        .filter(([v, e]) => !inBin(v, e.group))
        .map(([v, e]) => ({ v, e, found: searchEntry(searchable(v, e), terms), title: words ? nameMatch(e.title, words) : null }))
        .filter((x) => x.found !== null)
        .sort((a, b) => (b.title?.score ?? b.found!.score) - (a.title?.score ?? a.found!.score) || a.e.title.localeCompare(b.e.title));
      const found = all.slice(0, 5);
      return {
        names: names.map((name) => (words ? nameMatch(name, words) : null)),
        entries: await Promise.all(found.map(async ({ v, e, found, title }) => ({ entry: await labelled(summary(v, e), e), found: title ?? { score: found!.score, positions: [] } }))),
        more: all.length - found.length,
      };
    }),
    getEntry: command(async (id, entryId): Promise<EntryDetail> => {
      const [v, e] = entryOf(id, entryId);
      return {
        ...(await labelled(summary(v, e), e)),
        rawTitle: e.title,
        notes: e.notes,
        additionalUrls: e.additionalUrls ?? [],
        customFields: fieldViews(e.fields),
        facets: await facetsOf(e.fields, ctx.plugins.runs),
        attachments: e.attachments.map((a, index) => ({
          index,
          name: a.name,
          size: a.size,
          preview: a.text !== undefined ? "text" : a.image !== undefined ? "image" : "none",
        })),
        totp: e.totp && { status: "ready", digits: e.totp.digits, period: e.totp.period, algorithm: e.totp.algorithm, steam: false },
        strength: e.password ? estimateStrength(e.password) : null,
        historyCount: e.history.length,
        rememberedAccess: e.access,
        hiddenFromBrowser: e.hiddenFromBrowser ?? false,
        groupHidingFromBrowser: groupHidingFromBrowsers(v, e.group),
        groupPath: groupPath(v, e.group),
        deletesForGood: !v.recycleBin || !v.recycleBinEnabled || inBin(v, e.group),
      };
    }),
    revealPassword: command((id, entryId) => entryOf(id, entryId)[1].password),
    revealCustomField: command((id, entryId, name) => {
      const field = entryOf(id, entryId)[1].fields.find((f) => f.name === name);
      if (!field) throw notFound();
      return field.value;
    }),
    createEntry: command((id, groupId, input) => {
      const v = vault(id);
      group(v, groupId);
      const made: MockEntry = {
        id: `n${ctx.state.nextId++}`, title: "", brand: "", username: "", password: "", url: "", notes: "", tags: [],
        color: null, icon: { kind: "standard", number: 0 }, totp: null, attachments: [], fields: [], expires: null,
        created: now(), modified: now(), group: groupId, previousGroup: null, history: [], access: [],
        ...fieldsFrom(input, null),
      };
      v.entries.push(made);
      edited(v);
      return made.id;
    }),
    updateEntry: command((id, entryId, input, seenModified) => {
      const [v, e] = entryOf(id, entryId);
      if (seenModified !== null && e.modified !== seenModified) {
        throw new MockError("entryChanged", "This Entry changed while you were editing it: changes made elsewhere were Merged into it.");
      }
      const next = fieldsFrom(input, e);
      keepHistory(e);
      Object.assign(e, next);
      edited(v);
      return null;
    }),
    addTags: command((id, entryId, text) => {
      const [v, e] = entryOf(id, entryId);
      const added = [...new Set(text.split(/[,;:]/).map((tag) => tag.trim()))].filter((tag) => tag && !e.tags.includes(tag));
      if (added.length === 0) return null;
      keepHistory(e);
      e.tags = [...e.tags, ...added];
      edited(v);
      return null;
    }),
    removeTag: command((id, entryId, tag) => {
      const [v, e] = entryOf(id, entryId);
      if (!e.tags.includes(tag)) return null;
      keepHistory(e);
      e.tags = e.tags.filter((other) => other !== tag);
      edited(v);
      return null;
    }),
    moveEntry: command((id, entryId, to) => {
      const [v, e] = entryOf(id, entryId);
      group(v, to);
      moveTo(e, to);
      edited(v);
      return null;
    }),
    deleteEntry: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      removeEntry(v, e);
      edited(v);
      return null;
    }),
    restoreEntry: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      const to = restoreEntryIn(v, e);
      edited(v);
      return to;
    }),
    duplicateEntry: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      if (inBin(v, e.group)) throw new MockError("invalid", "Restore the Entry from the Recycle Bin first.");
      const copy: MockEntry = {
        ...structuredClone(e),
        id: `e${ctx.state.nextId++}`,
        title: `${e.title} - Copy`,
        created: now(),
        modified: now(),
        previousGroup: null,
        history: [],
        // Access decisions stay with the original: a site asks again for the copy.
        access: [],
      };
      v.entries.splice(v.entries.indexOf(e) + 1, 0, copy);
      edited(v);
      return copy.id;
    }),
    moveEntries: command((id, keys, to) => {
      const v = vault(id);
      group(v, to);
      return eachEntry(keys, (ev, e) => {
        if (ev !== v || e.group === to) return false;
        moveTo(e, to);
        return true;
      });
    }),
    deleteEntries: command((keys) =>
      eachEntry(keys, (v, e) => {
        removeEntry(v, e);
        return true;
      }),
    ),
    entriesDeletedForGood: command((keys) =>
      keys.filter(({ vault: id, entry }) => {
        const v = ctx.state.vaults.find((x) => x.id === id && !x.locked);
        const e = v?.entries.find((x) => x.id === entry);
        return !!v && !!e && (!v.recycleBin || !v.recycleBinEnabled || inBin(v, e.group));
      }).length,
    ),
    restoreEntries: command((keys) =>
      eachEntry(keys, (v, e) => {
        restoreEntryIn(v, e);
        return true;
      }),
    ),
    editEntries: command((keys, edit) =>
      eachEntry(keys, (_, e) => {
        if (edit.kind === "addTags") {
          const added = [...new Set(edit.text.split(/[,;:]/).map((tag) => tag.trim()))].filter((tag) => tag && !e.tags.includes(tag));
          if (added.length === 0) return true;
          keepHistory(e);
          e.tags = [...e.tags, ...added];
        } else {
          if (e.color === edit.color) return true;
          keepHistory(e);
          e.color = edit.color;
        }
        return true;
      }),
    ),
    setTagColor: command((id, tag, color) => {
      const v = vault(id);
      const colors = { ...v.tagColors };
      if (colors[tag] === (color ?? undefined)) return null;
      if (color) colors[tag] = color;
      else delete colors[tag];
      v.tagColors = colors;
      edited(v);
      return null;
    }),
    openEntryUrl: command((id, entryId, link: EntryLink) => {
      const e = entryOf(id, entryId)[1];
      const url = (link.kind === "url" ? e.url : link.kind === "additionalUrl" ? (e.additionalUrls?.[link.index] ?? "") : link.url).trim();
      const bare = link.kind !== "inNotes" && /^[^\s:/]+(:\d+)?(\/\S*)?$/.test(url) && url !== "";
      const web = (/^https?:\/\/\S+$/i.test(url) && (link.kind !== "inNotes" || e.notes.includes(url))) || bare;
      if (!web) throw new MockError("invalid", "keefast opens only web addresses, starting with http or https.");
      // The mock doesn't open tabs: screenshots and tests would collect them.
      console.info(`keefast mock: would open ${url} in the browser`);
      return null;
    }),
    listCustomIcons: command((id) => vault(id).customIcons.map((c) => ({ id: c.id, url: c.png }))),
    importCustomIcon: command((id) => {
      const v = vault(id);
      const made = `i${ctx.state.nextId++}`;
      const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="14" fill="#a970ff"/></svg>`;
      v.customIcons.push({ id: made, png: `data:image/svg+xml,${encodeURIComponent(svg)}` });
      edited(v);
      return made;
    }),
  } satisfies Partial<Commands>;
}
