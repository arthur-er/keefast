// The mock's Dropbox commands: the account, and a folder picker over the prototype's Dropbox.

import type { Commands } from "@/api/backend";
import { command, MockError } from "../command";
import type { MockContext } from "../context";

/** The prototype's Dropbox: folders, and files with when they changed and their size. */
const today = (time: string) => `${new Date().toISOString().slice(0, 11)}${time}Z`;

const yesterday = (time: string) => `${new Date(Date.now() - 86_400_000).toISOString().slice(0, 11)}${time}Z`;

const DROPBOX_TREE: Record<string, [name: string, modified?: string, size?: number][]> = {
  "": [["Apps"], ["Documents"], ["Photos"], ["Shared"], ["Old-2019.kdbx", "2019-03-12T10:20:00Z", 65_536]],
  "/apps": [["keefast"], ["Obsidian"]],
  "/apps/keefast": [
    ["Archive"], ["Backups"], ["Shared with Ana"],
    ["Family.kdbx", yesterday("21:40:00"), 98_304],
    ["Old-laptop.kdbx", "2025-02-14T08:00:00Z", 58_368],
    ["Travel.kdbx", "2026-08-03T08:00:00Z", 24_576],
    ["Work.kdbx", today("09:12:00"), 217_088],
  ],
  "/apps/keefast/archive": [["Personal-2023.kdbx", "2023-12-31T18:00:00Z", 72_704]],
  "/apps/keefast/backups": [["Work-2026-09.kdbx", "2026-09-30T18:00:00Z", 212_992], ["Work-2026-08.kdbx", "2026-08-31T18:00:00Z", 205_824]],
  "/apps/keefast/shared with ana": [],
  "/apps/obsidian": [],
  "/documents": [["Taxes"], ["Household.kdbx", "2026-06-02T08:00:00Z", 38_912], ["Taxes 2025.pdf", "2026-04-10T08:00:00Z", 412_000]],
  "/documents/taxes": [],
  "/photos": [],
  "/shared": [["Team.kdbx", today("08:03:00"), 143_360]],
};

/** The Dropbox commands, over the mock's shared state. */
export function dropboxCommands(ctx: MockContext) {
  const { changed } = ctx;

  return {
    dropboxStatus: command(() => ({ available: true, account: ctx.state.dropboxAccount, connecting: ctx.state.dropboxConnecting !== null })),
    dropboxConnect: command(async () => {
      // "Allowed in the browser" after a few seconds, unless stopped first.
      await new Promise<void>((resolve, reject) => {
        const timer = setTimeout(resolve, 4000);
        ctx.state.dropboxConnecting = () => {
          clearTimeout(timer);
          reject(new MockError("cancelled", "Connecting Dropbox was stopped."));
        };
      }).finally(() => (ctx.state.dropboxConnecting = null));
      ctx.state.dropboxAccount = { name: "Arthur Rezende", email: "arthur-er@protonmail.com" };
      // Saves kept on this machine meanwhile upload at once.
      for (const v of ctx.state.vaults) {
        if (!v.sync) continue;
        v.sync = "synced";
        v.trouble = null;
      }
      changed();
      return ctx.state.dropboxAccount;
    }),
    dropboxConnectAnother: command(async () => {
      // Signed in as someone else "in the browser"; the account from before stays if stopped.
      await new Promise<void>((resolve, reject) => {
        const timer = setTimeout(resolve, 4000);
        ctx.state.dropboxConnecting = () => {
          clearTimeout(timer);
          reject(new MockError("cancelled", "Connecting Dropbox was stopped."));
        };
      }).finally(() => (ctx.state.dropboxConnecting = null));
      ctx.state.dropboxAccount = { name: "Rezende Family", email: "family@rezende.dev" };
      return ctx.state.dropboxAccount;
    }),
    dropboxReopenConnectPage: command(() => null),
    dropboxCancelConnect: command(() => {
      ctx.state.dropboxConnecting?.();
      return null;
    }),
    dropboxDisconnect: command(() => {
      ctx.state.dropboxAccount = null;
      // Dropbox Vaults stay open, saving to the local cache until Dropbox is connected again.
      for (const v of ctx.state.vaults) if (v.sync) v.sync = "offline";
      changed();
      return null;
    }),
    dropboxListFolder: command(async (path: string) => {
      if (!ctx.state.dropboxAccount) throw new MockError("dropbox", "Dropbox no longer lets keefast in. Connect your account again.");
      await new Promise((resolve) => setTimeout(resolve, 250));
      const items = DROPBOX_TREE[path.toLowerCase()];
      if (!items) throw new MockError("dropbox", "That is no longer in Dropbox.");
      return items.map(([name, modified, size]) => {
        const isFolder = modified === undefined;
        return {
          name,
          path: `${path}/${name}`,
          isFolder,
          size: isFolder ? null : size!,
          modified: isFolder ? null : Date.parse(modified) / 1000,
          location: { provider: "dropbox" as const, path: `${path}/${name}` },
        };
      });
    }),
  } satisfies Partial<Commands>;
}
