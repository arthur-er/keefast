// Entry editor A's form, as plain data: the draft made from an Entry (or a new one), whether it
// changed, what is wrong with it, and the `EntryInput` it saves as.
//
// Secrets stay in the backend until the user wants them: the password and protected custom
// fields start as `null` ("kept as they are") and are only revealed when the user shows or edits
// them. A revealed value the user didn't change still saves as kept.
//
// Plugins' facets with an editor section (a Card) are edited in sections of their own: their
// Owned fields are left out of `fields`, and saved after them as the custom fields they are.
//
// The Entry's other URLs are edited under its URL, as KeePassXC keeps them: custom fields named
// `KP2A_URL`, `KP2A_URL_1`… (ADR 0002). They are left out of `fields`, keep their names when
// saved, and new ones take the first name free.

import type { Color, CustomFieldInput, CustomFieldView, EntryDetail, EntryInput, GroupId, IconChoice } from "@/bindings";
import { type FacetDraft, facetDrafts, rowSaves } from "@/screens/plugins/editing";

/** The standard fields every Entry has, which no custom field may be named. */
export const STANDARD_FIELDS: readonly string[] = ["Title", "UserName", "Password", "URL", "Notes"];

export interface FieldRow {
  /** Stable while editing, for React. */
  key: number;
  name: string;
  /** `null`: the saved value, not revealed. */
  value: string | null;
  protected: boolean;
  /** The field's name in the saved Entry, for a field it had; `null` for a new one. */
  original: string | null;
  /** The saved value, once revealed: a value equal to it saves as kept. */
  savedValue: string | null;
}

/** One of the Entry's other URLs. */
export interface UrlRow {
  key: number;
  value: string;
  /** The field it is saved in, for one the Entry had; `null` for a new one. */
  original: string | null;
}

/** Whether a custom field holds one of the Entry's other URLs, as KeePassXC names them. A
 * protected one stays a custom field, masked as the user chose. */
export function isUrlField(field: Pick<CustomFieldView, "name" | "protected">): boolean {
  return /^KP2A_URL/.test(field.name) && !field.protected;
}

export interface Draft {
  title: string;
  username: string;
  /** `null`: the saved password, not revealed. */
  password: string | null;
  /** The saved password, once revealed. */
  savedPassword: string | null;
  url: string;
  /** The Entry's other URLs, after `url`. */
  urls: UrlRow[];
  notes: string;
  /** The Group the Entry is in, or goes into: moving it is part of saving. */
  group: GroupId;
  fields: FieldRow[];
  /** Plugins' facets edited in sections of their own, such as a Card. */
  facets: FacetDraft[];
  tags: string[];
  color: Color | null;
  icon: IconChoice;
  expires: boolean;
  /** `YYYY-MM-DD`, also kept while expiry is off, to turn it back on. */
  expiry: string;
}

let nextKey = 1;
export const rowKey = () => nextKey++;

/** The draft of an Entry as it is saved. The fields TOTP settings are kept in (`totpStorage`)
 * are left out while it has TOTP: the editor shows them as the TOTP row, and saves them as they
 * are. */
export function draftOf(entry: EntryDetail): Draft {
  const hideTotp = entry.totp !== null;
  const facets = facetDrafts(entry.facets, rowKey);
  return {
    title: entry.rawTitle,
    username: entry.username,
    password: entry.hasPassword ? null : "",
    savedPassword: entry.hasPassword ? null : "",
    url: entry.url,
    urls: entry.customFields
      .filter((field, index) => isUrlField(field) && !facets.owned.has(index))
      .map((field) => ({ key: rowKey(), value: field.value ?? "", original: field.name })),
    notes: entry.notes,
    group: entry.group,
    fields: entry.customFields
      .filter((field, index) => !(hideTotp && field.totpStorage) && !facets.owned.has(index) && !isUrlField(field))
      .map((field) => ({
        key: rowKey(),
        name: field.name,
        value: field.value ?? (field.isEmpty ? "" : null),
        protected: field.protected,
        original: field.name,
        savedValue: field.value ?? (field.isEmpty ? "" : null),
      })),
    facets: facets.drafts,
    tags: [...entry.tags],
    color: entry.color,
    icon: entry.icon.kind === "custom" ? { kind: "custom", id: entry.icon.id } : { kind: "standard", number: entry.icon.number },
    expires: entry.expires !== null,
    expiry: entry.expires !== null ? isoDate(entry.expires) : "",
  };
}

/** A new Entry's draft, going into `group`. Made while a tag or a colour is shown, it has it,
 * so it shows there. */
export function newDraft(group: GroupId, defaults: { tags?: string[]; color?: Color | null } = {}): Draft {
  return {
    title: "",
    username: "",
    password: "",
    savedPassword: "",
    url: "",
    urls: [],
    notes: "",
    group,
    fields: [],
    facets: [],
    tags: defaults.tags ?? [],
    color: defaults.color ?? null,
    icon: { kind: "standard", number: 0 },
    expires: false,
    expiry: "",
  };
}

/** A date as `YYYY-MM-DD`, in UTC as the backend reads it. Times are seconds since 1970. */
export function isoDate(seconds: number): string {
  return new Date(seconds * 1000).toISOString().slice(0, 10);
}

/** `YYYY-MM-DD` `days` after `from` (seconds since 1970). */
export function dateIn(days: number, from = Date.now() / 1000): string {
  return isoDate(from + days * 86400);
}

export function validDate(text: string): boolean {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(text)) return false;
  const date = new Date(`${text}T00:00:00Z`);
  return !Number.isNaN(date.getTime()) && date.toISOString().slice(0, 10) === text;
}

/** Whether the draft's expiry has passed by `now` (seconds). */
export function draftExpired(draft: Draft, now = Date.now() / 1000): boolean {
  return draft.expires && validDate(draft.expiry) && Date.parse(`${draft.expiry}T00:00:00Z`) / 1000 <= now;
}

/** Tags typed into the tag field: split on commas and semicolons, as KeePass does. */
export function splitTags(text: string): string[] {
  return text
    .split(/[,;]/)
    .map((tag) => tag.trim())
    .filter(Boolean);
}

/** `tags` with the ones in `text` added, each once. */
export function addTags(tags: readonly string[], text: string): string[] {
  const next = [...tags];
  for (const tag of splitTags(text)) if (!next.includes(tag)) next.push(tag);
  return next;
}

/** The tags to offer for what is typed in a tag field: the Vault's tags the Entry doesn't have
 * that hold it, and creating it unless it exists already. With nothing typed, the Vault's tags
 * the Entry doesn't have, to pick from. Only the last of several typed with commas counts. */
export function tagOptions(text: string, known: readonly string[], tags: readonly string[]): { tag: string; create: boolean }[] {
  const typed = text.split(/[,;]/).pop()!.trim();
  const query = typed.toLowerCase();
  const left = known.filter((tag) => !tags.includes(tag));
  if (!query) return left.slice(0, 8).map((tag) => ({ tag, create: false }));
  const matching = left.filter((tag) => tag.toLowerCase().includes(query)).slice(0, 6);
  const exact = known.some((tag) => tag.toLowerCase() === query) || tags.some((tag) => tag.toLowerCase() === query);
  return [...matching.map((tag) => ({ tag, create: false })), ...(exact ? [] : [{ tag: typed, create: true }])];
}

/** What the draft would change, comparable with `===` after `JSON.stringify`. */
function comparable(draft: Draft) {
  return {
    title: draft.title,
    username: draft.username,
    password: draft.password === null || draft.password === draft.savedPassword ? null : draft.password,
    url: draft.url,
    urls: draft.urls.map((row) => ({ value: row.value, original: row.original })),
    notes: draft.notes,
    group: draft.group,
    fields: draft.fields.map((row) => ({
      name: row.name,
      value: row.value === null || row.value === row.savedValue ? null : row.value,
      protected: row.protected,
      original: row.original,
    })),
    facets: draft.facets.map((facet) => ({
      plugin: facet.plugin,
      facet: facet.facet,
      rows: facet.rows.map((row) => ({
        value: row.value === null || row.value === row.savedValue ? null : row.value,
        protected: row.protected,
        original: row.original,
      })),
    })),
    tags: draft.tags,
    color: draft.color,
    icon: draft.icon,
    expiry: draft.expires ? draft.expiry : null,
  };
}

/** Whether `draft` differs from `saved`, the draft it started as. */
export function isDirty(saved: Draft, draft: Draft): boolean {
  return JSON.stringify(comparable(saved)) !== JSON.stringify(comparable(draft));
}

export type DraftError = "fieldNameEmpty" | "fieldNameTaken" | "expiry";

export const ERROR_TEXT: Record<DraftError, string> = {
  fieldNameEmpty: "Give every custom field a name.",
  fieldNameTaken: "Each field needs a name of its own, other than Title, UserName, Password, URL or Notes.",
  expiry: "Type the expiry date as YYYY-MM-DD, such as 2027-01-31.",
};

export interface Problems {
  errors: DraftError[];
  /** Keys of the custom field rows whose names are wrong. */
  fields: Set<number>;
  expiry: boolean;
}

/** What keeps the draft from saving, as the backend would refuse it; `null` when nothing.
 * `hidden` are the names of fields saved as they are (TOTP's). */
export function problems(draft: Draft, hidden: readonly string[] = []): Problems | null {
  const found: Problems = { errors: [], fields: new Set(), expiry: false };
  const add = (error: DraftError) => found.errors.includes(error) || found.errors.push(error);
  // Owned fields have their names whether they save or not.
  const seen = new Set([
    ...hidden,
    ...draft.facets.flatMap((facet) => facet.rows.map((row) => row.name)),
    // The other URLs keep their fields' names.
    ...draft.urls.flatMap((row) => (row.original !== null && row.value.trim() ? [row.original] : [])),
  ]);
  for (const row of draft.fields) {
    const name = row.name.trim();
    if (!name) {
      found.fields.add(row.key);
      add("fieldNameEmpty");
      continue;
    }
    if (STANDARD_FIELDS.includes(name) || seen.has(name)) {
      found.fields.add(row.key);
      add("fieldNameTaken");
    }
    seen.add(name);
  }
  if (draft.expires && !validDate(draft.expiry)) {
    found.expiry = true;
    add("expiry");
  }
  return found.errors.length ? found : null;
}

/** The fields of `entry` the editor doesn't show (TOTP's), to save as they are. */
export function hiddenFields(entry: EntryDetail | null, draft: Draft): { name: string; index: number; protected: boolean }[] {
  if (!entry) return [];
  const rows = [...draft.fields, ...draft.facets.flatMap((facet) => facet.rows)];
  const shown = new Set(rows.flatMap((row) => (row.original === null ? [] : [row.original])));
  return entry.customFields.flatMap((field, index) =>
    field.totpStorage && !shown.has(field.name) ? [{ name: field.name, index, protected: field.protected }] : [],
  );
}

/** The index of the saved field named `name` in `entry`, as it is now. */
export function savedIndex(entry: EntryDetail | null, name: string | null): number | null {
  if (!entry || name === null) return null;
  const index = entry.customFields.findIndex((field) => field.name === name);
  return index < 0 ? null : index;
}

/** The `EntryInput` the draft saves as. `entry` is the Entry as it is now (`null` for a new
 * one): kept values are found in it by name, so its fields may have moved since editing began. */
export function toInput(draft: Draft, entry: EntryDetail | null): EntryInput {
  const kept = (value: string | null, saved: string | null) => value === null || (saved !== null && value === saved);
  const input = (row: Pick<FieldRow, "name" | "value" | "protected" | "original" | "savedValue">): CustomFieldInput => {
    const index = savedIndex(entry, row.original);
    const keep = index !== null && kept(row.value, row.savedValue);
    return { name: row.name.trim(), value: keep ? null : (row.value ?? ""), protected: row.protected, original: keep ? index : null };
  };
  const fields: CustomFieldInput[] = draft.fields.map(input);
  fields.push(...urlFields(draft, entry));
  // A facet's Owned fields, after the others; a removed facet's are left out, so they go.
  for (const facet of draft.facets) {
    for (const row of facet.rows) if (rowSaves(facet, row)) fields.push(input(row));
  }
  for (const hidden of hiddenFields(entry, draft)) {
    fields.push({ name: hidden.name, value: null, protected: hidden.protected, original: hidden.index });
  }
  return {
    title: draft.title,
    username: draft.username,
    password: kept(draft.password, draft.savedPassword) ? null : draft.password,
    url: draft.url,
    notes: draft.notes,
    customFields: fields,
    tags: draft.tags,
    color: draft.color,
    icon: draft.icon,
    expires: draft.expires ? draft.expiry : null,
  };
}

/** The custom fields the draft's other URLs save as: a URL the user didn't change keeps its field
 * as it is, an edited one its name, and a new one the first `KP2A_URL…` name free. Blank ones
 * are left out, so they go. */
export function urlFields(draft: Draft, entry: EntryDetail | null): CustomFieldInput[] {
  const rows = draft.urls.filter((row) => row.value.trim());
  const taken = new Set([
    ...rows.flatMap((row) => (row.original === null ? [] : [row.original])),
    ...draft.fields.map((row) => row.name.trim()),
    ...(entry?.customFields.filter((field) => !isUrlField(field)).map((field) => field.name) ?? []),
  ]);
  const freeName = () => {
    if (!taken.has("KP2A_URL")) return "KP2A_URL";
    let n = 1;
    while (taken.has(`KP2A_URL_${n}`)) n++;
    return `KP2A_URL_${n}`;
  };
  return rows.map((row) => {
    const index = savedIndex(entry, row.original);
    const saved = index === null ? null : entry!.customFields[index];
    if (saved && saved.value === row.value) {
      return { name: saved.name, value: null, protected: false, original: index };
    }
    const name = row.original ?? freeName();
    taken.add(name);
    return { name, value: row.value.trim(), protected: false, original: null };
  });
}
