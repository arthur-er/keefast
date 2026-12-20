// Reading and changing the fake Vaults' Groups and Entries, without the workspace around them.

import type { CustomFieldView, IconView, Location, LocationView, SmartList, SmartListCounts } from "@/bindings";
import { onSmartList } from "@/shell/smartLists";
import { notFound } from "./command";
import { BRAND_COLORS, type MockEntry, type MockGroup, type MockVault } from "./data";

export const now = () => Math.floor(Date.now() / 1000);

/** A stand-in favicon: the prototype's tinted monogram tile. */
export function monogram(entry: MockEntry): string | null {
  if (!entry.url) return null;
  const color = BRAND_COLORS[entry.brand] ?? "#3a3d45";
  const letter = (entry.title.trim()[0] ?? "?").toUpperCase().replace(/[<&>"]/g, "");
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" rx="7" fill="${color}"/><text x="16" y="21.5" font-family="Inter,system-ui,sans-serif" font-size="15" font-weight="600" fill="#fff" text-anchor="middle">${letter}</text></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

export function locationView(location: Location, keyFile: string | null = null): LocationView {
  const name = location.path.split("/").pop()!.replace(/\.[^.]+$/, "");
  return {
    ...location,
    name,
    description: location.provider === "dropbox" ? `Dropbox: ${location.path}` : location.path,
    keyFile,
  };
}

export function group(v: MockVault, id: string): MockGroup {
  const g = v.groups.find((x) => x.id === id);
  if (!g) throw notFound();
  return g;
}

/** The name of the Group hiding the Entries of `groupId` from browsers: the nearest of it and the
 * Groups above that says, when that one hides them, as the backend reads `BrowserHideEntry`. */
export function groupHidingFromBrowsers(v: MockVault, groupId: string): string | null {
  for (let g: MockGroup | undefined = group(v, groupId); g; g = v.groups.find((x) => x.id === g!.parent)) {
    if (g.hidesFromBrowsers !== undefined) return g.hidesFromBrowsers ? g.name : null;
  }
  return null;
}

export function inBin(v: MockVault, groupId: string): boolean {
  for (let g: MockGroup | undefined = group(v, groupId); g; g = v.groups.find((x) => x.id === g!.parent)) {
    if (g.id === v.recycleBin) return true;
  }
  return false;
}

export function descendants(v: MockVault, groupId: string): Set<string> {
  const out = new Set([groupId]);
  let grew = true;
  while (grew) {
    grew = false;
    for (const g of v.groups) {
      if (g.parent && out.has(g.parent) && !out.has(g.id)) {
        out.add(g.id);
        grew = true;
      }
    }
  }
  return out;
}

function snapshotVersion(e: MockEntry): MockEntry["history"][number] {
  return {
    modified: e.modified,
    title: e.title,
    username: e.username,
    password: e.password,
    url: e.url,
    notes: e.notes,
    tags: [...e.tags],
    color: e.color,
    fields: structuredClone(e.fields),
    totp: e.totp && { ...e.totp },
    attachments: e.attachments.map((a) => a.name),
    icon: structuredClone(e.icon),
    expires: e.expires,
  };
}

export function keepHistory(e: MockEntry) {
  e.history.push(snapshotVersion(e));
  e.modified = now();
}

export function icon(v: MockVault, e: MockEntry): IconView {
  if (e.icon.kind === "custom") {
    const id = e.icon.id;
    const custom = v.customIcons.find((c) => c.id === id);
    if (custom) return { kind: "custom", id, url: custom.png };
    return { kind: "standard", number: 0 };
  }
  return e.icon;
}

export function fieldViews(fields: MockEntry["fields"]): CustomFieldView[] {
  return fields.map((f) => ({
    name: f.name,
    protected: f.protected,
    value: f.protected ? null : f.value,
    isEmpty: f.value === "",
    // The mock keeps TOTP apart from the fields (`MockEntry.totp`), so none holds it.
    totpStorage: false,
  }));
}

export function groupIcon(g: MockGroup): IconView {
  return { kind: "standard", number: g.icon ?? 48 };
}

export function onList(list: SmartList, e: MockEntry): boolean {
  const expired = e.expires !== null && e.expires <= now();
  return onSmartList(list, { hasTotp: e.totp !== null, modified: e.modified, expired }, now());
}

export function smartListCounts(v: MockVault): SmartListCounts {
  const count = (list: SmartList) => (v.locked ? 0 : v.entries.filter((e) => !inBin(v, e.group) && onList(list, e)).length);
  return { withTotp: count("withTotp"), recentlyModified: count("recentlyModified"), expired: count("expired") };
}
