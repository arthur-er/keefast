// A stand-in for the backend's Entry search (crates/core/src/search.rs), enough for the UI's tests
// and screenshots: words found as typed (case and accents ignored), the same operators (`tag:`,
// `url:`, `user:`, `group:`, `has:totp`, `has:file`, `is:expired`, `-`), and the same hits: what
// the title and username matched, and the other places words were found. Protected values are
// never searched, as there.

import type { FoundIn, SearchHits } from "@/bindings";

/** What the search looks at of an Entry. */
export interface Searchable {
  title: string;
  username: string;
  url: string;
  notes: string;
  tags: string[];
  fields: { name: string; value: string; protected: boolean }[];
  additionalUrls?: string[];
  attachments: { name: string }[];
  hasTotp: boolean;
  expired: boolean;
  /** The name of the Group it is in. */
  group: string;
}

type Place = "tag" | "url" | "username" | "group";

type Term =
  | { negated: boolean; kind: "word"; word: string; only: Place | null }
  | { negated: boolean; kind: "has"; what: "totp" | "file" }
  | { negated: boolean; kind: "expired" };

/** A character as the search compares it: lowercased, without its accent. One for one, so
 * positions stay the text's own. */
function fold(text: string): string {
  return [...text].map((ch) => ch.normalize("NFD")[0]!.toLowerCase()).join("");
}

/** The query's terms, as `EntrySearch::with_operators` parses them. */
export function parseQuery(query: string): Term[] {
  const tokens: string[] = [];
  let token = "";
  let quoted = false;
  for (const ch of query) {
    if (ch === '"') quoted = !quoted;
    else if (/\s/.test(ch) && !quoted) {
      if (token) tokens.push(token);
      token = "";
    } else token += ch;
  }
  if (token) tokens.push(token);
  return tokens.flatMap((token): Term[] => {
    const negated = token.startsWith("-") && token.length > 1;
    const rest = negated ? token.slice(1) : token;
    const colon = rest.indexOf(":");
    const word = (text: string, only: Place | null): Term[] => (text.trim() ? [{ negated, kind: "word", word: fold(text.trim()), only }] : []);
    if (colon < 0) return word(rest, null);
    const operator = rest.slice(0, colon).toLowerCase();
    const value = rest.slice(colon + 1);
    const places: Record<string, Place> = { tag: "tag", url: "url", user: "username", username: "username", group: "group" };
    if (places[operator]) return word(value, places[operator]!);
    const lower = value.toLowerCase();
    if ((operator === "has" || operator === "is") && !lower) return [];
    if (operator === "has" && ["totp", "otp", "2fa"].includes(lower)) return [{ negated, kind: "has", what: "totp" }];
    if (operator === "has" && ["file", "files", "attachment", "attachments"].includes(lower)) return [{ negated, kind: "has", what: "file" }];
    if (operator === "is" && lower === "expired") return [{ negated, kind: "expired" }];
    return word(rest, null);
  });
}

interface Field {
  weight: number;
  source: FoundIn | "title" | "username";
  place: Place | null;
  text: string;
}

function fieldsOf(entry: Searchable): Field[] {
  const fields: Field[] = [
    { weight: 4, source: "title", place: null, text: entry.title },
    { weight: 3, source: "username", place: "username", text: entry.username },
    { weight: 3, source: { kind: "url" }, place: "url", text: entry.url },
    ...(entry.additionalUrls ?? []).map((url): Field => ({ weight: 3, source: { kind: "additionalUrl" }, place: "url", text: url })),
    { weight: 1, source: { kind: "notes" }, place: null, text: entry.notes },
    ...entry.tags.map((tag): Field => ({ weight: 2, source: { kind: "tag", name: tag }, place: "tag", text: tag })),
    ...entry.fields.flatMap((field): Field[] => [
      { weight: 1, source: { kind: "customField", name: field.name }, place: null, text: field.name },
      ...(field.protected ? [] : [{ weight: 1, source: { kind: "customField", name: field.name }, place: null, text: field.value } as Field]),
    ]),
    { weight: 1, source: { kind: "group", name: entry.group }, place: "group", text: entry.group },
    ...entry.attachments.map((attachment): Field => ({ weight: 1, source: { kind: "attachment", name: attachment.name }, place: null, text: attachment.name })),
  ];
  return fields.filter((field) => field.text !== "");
}

/** How well the Entry matches, with what the list shows of why, or `null` if it doesn't. */
export function searchEntry(entry: Searchable, terms: Term[]): { score: number; hits: SearchHits } | null {
  const fields = fieldsOf(entry);
  const hits: SearchHits = { title: [], username: [], elsewhere: [] };
  let score = 0;
  for (const term of terms) {
    let holds: boolean;
    if (term.kind === "has") holds = term.what === "totp" ? entry.hasTotp : entry.attachments.length > 0;
    else if (term.kind === "expired") holds = entry.expired;
    else {
      const places = fields.filter((field) => term.only === null || field.place === term.only);
      const found = places.flatMap((field) => {
        const at = fold(field.text).indexOf(term.word);
        return at < 0 ? [] : [{ field, at, score: field.weight * (at === 0 ? 2 : 1) }];
      });
      holds = found.length > 0;
      if (holds && !term.negated) {
        const best = found.reduce((a, b) => (b.score > a.score ? b : a));
        score += best.score;
        for (const { field, at } of found) {
          const positions = Array.from({ length: term.word.length }, (_, index) => at + index);
          if (field.source === "title") hits.title.push(...positions);
          if (field.source === "username") hits.username.push(...positions);
        }
        const source = best.field.source;
        if (source !== "title" && source !== "username" && !hits.elsewhere.some((known) => JSON.stringify(known) === JSON.stringify(source))) {
          hits.elsewhere.push(source);
        }
      }
    }
    if (holds === term.negated) return null;
  }
  const tidy = (positions: number[]) => [...new Set(positions)].sort((a, b) => a - b);
  return { score, hits: { title: tidy(hits.title), username: tidy(hits.username), elsewhere: hits.elsewhere } };
}
