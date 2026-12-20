// The mock's browser commands: browser Pairings, and the access and login requests they make.

import type { Commands } from "@/api/backend";
import type { LoginEdits, LoginTarget } from "@/bindings";
import { command, MockError, notFound } from "../command";
import type { MockContext } from "../context";
import { inBin, keepHistory, now } from "../model";

function requireName(name: string) {
  if (!name.trim()) throw new MockError("invalid", "Give this browser a name.");
}

/** The browser commands, over the mock's shared state. */
export function browserCommands(ctx: MockContext) {
  const { changed, vault, entryOf, edited } = ctx;

  return {
    setHiddenFromBrowser: command((id, entryId, hidden: boolean) => {
      const [v, e] = entryOf(id, entryId);
      e.hiddenFromBrowser = hidden;
      edited(v);
      return null;
    }),
    forgetAccess: command((id, entryId, host) => {
      const [v, e] = entryOf(id, entryId);
      e.access = host === null ? [] : e.access.filter((a) => a.host !== host);
      edited(v);
      return null;
    }),
    setDefaultAccessPolicy: command((id, policy) => {
      const v = vault(id);
      v.policy = policy;
      edited(v);
      return null;
    }),
    renamePairing: command((id, name, to: string) => {
      const v = vault(id);
      const pairing = v.pairings.find((p) => p.name === name);
      if (!pairing) throw new MockError("invalid", "This browser is no longer paired with the Vault.");
      const label = to.trim();
      if (!label) throw new MockError("invalid", "Give this browser a name.");
      if (v.pairings.some((p) => p !== pairing && (p.name === label || p.label === label))) throw new MockError("invalid", "This Vault already has a browser with this name.");
      pairing.label = label === name ? undefined : label;
      edited(v);
      return null;
    }),
    revokePairing: command((id, name) => {
      const v = vault(id);
      if (!v.pairings.some((p) => p.name === name)) throw new MockError("invalid", "This browser is no longer paired with the Vault.");
      v.pairings = v.pairings.filter((p) => p.name !== name);
      edited(v);
      return null;
    }),
    approvePairing: command((id, name) => {
      const pending = ctx.state.pendingPairing;
      if (!pending || pending.id !== id) return null;
      requireName(name);
      const v = vault(pending.vault);
      if (v.pairings.some((p) => p.name === name.trim())) throw new MockError("invalid", "This Vault already has a browser with this name.");
      v.pairings.push({ name: name.trim(), created: now(), lastUsed: null });
      ctx.state.pendingPairing = null;
      edited(v);
      return null;
    }),
    denyPairing: command((id) => {
      if (ctx.state.pendingPairing?.id === id) ctx.state.pendingPairing = null;
      changed();
      return null;
    }),
    answerAccess: command((id, allow, remember) => {
      const pending = ctx.state.pendingAccess;
      if (!pending || pending.id !== id) return null;
      ctx.state.pendingAccess = null;
      if (remember) {
        for (const [vaultId, entryId] of pending.entries) {
          const e = ctx.state.vaults.find((v) => v.id === vaultId)?.entries.find((x) => x.id === entryId);
          for (const host of [pending.site, pending.formSite]) if (host) e?.access.push({ host, allowed: allow });
        }
      }
      changed();
      return null;
    }),
    saveLogin: command((id, target: LoginTarget, edits: LoginEdits) => {
      const pending = ctx.state.pendingLogin;
      if (!pending || pending.id !== id) throw notFound();
      const v = vault(target.vault);
      // As the backend: the username the user gave it, and a new Entry's title, or the site's.
      const username = edits.username ?? pending.username;
      const title = edits.title?.trim() || pending.site;
      if (target.kind === "update") {
        const e = v.entries.find((x) => x.id === target.entry);
        if (!e) throw notFound();
        keepHistory(e);
        // A login without a username keeps the Entry's.
        Object.assign(e, { username: username || e.username, password: pending.password });
      } else {
        let groupId = target.group;
        if (groupId === null) {
          groupId = v.browserGroup ?? `g${ctx.state.nextId++}`;
          if (!v.browserGroup) {
            v.groups.push({ id: groupId, name: "Browser", parent: v.groups.find((g) => g.parent === null)!.id });
            v.browserGroup = groupId;
          }
        }
        if (inBin(v, groupId)) throw new MockError("invalid", "Entries from the browser can't be saved in the Recycle Bin.");
        v.entries.push({
          id: `n${ctx.state.nextId++}`, title, brand: "", username, password: pending.password,
          url: `https://${pending.site}`, notes: "", tags: [], color: null, icon: { kind: "standard", number: 1 }, totp: null,
          attachments: [], fields: [], expires: null, created: now(), modified: now(), group: groupId, previousGroup: null, history: [], access: [],
        });
      }
      ctx.state.pendingLogin = null;
      edited(v);
      return null;
    }),
    cancelLogin: command((id) => {
      if (ctx.state.pendingLogin?.id === id) ctx.state.pendingLogin = null;
      changed();
      return null;
    }),
  } satisfies Partial<Commands>;
}
