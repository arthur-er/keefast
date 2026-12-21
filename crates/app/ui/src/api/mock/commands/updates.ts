// The mock's update commands: checking for, downloading and installing a new version.

import type { Commands } from "@/api/backend";
import { command, MockError } from "../command";
import type { MockContext } from "../context";

export function mockRelease(version: string) {
  return { version, releasePage: `https://github.com/arthur-er/keefast/releases/tag/v${version}` };
}

/** The update commands, over the mock's shared state. */
export function updateCommands(ctx: MockContext) {
  const { changed, setUpdates } = ctx;

  return {
    setCheckForUpdates: command((enabled: boolean) => {
      ctx.state.settings.checkForUpdates = enabled;
      changed();
      return null;
    }),
    getUpdates: command(() => structuredClone(ctx.state.updates)),
    checkForUpdatesNow: command(async () => {
      setUpdates({ kind: "checking" });
      await new Promise((resolve) => setTimeout(resolve, 600));
      setUpdates(ctx.state.release ? { kind: "available", update: mockRelease(ctx.state.release) } : { kind: "upToDate", checkedAt: Math.floor(Date.now() / 1000) });
      return structuredClone(ctx.state.updates);
    }),
    // Downloads in a few steps, then "restarts" into the new version.
    installUpdate: command(() => {
      const status = ctx.state.updates.status;
      if (status.kind !== "available" && status.kind !== "failed") throw new MockError("notFound", "There's no update to install.");
      if (!ctx.state.updates.installsUpdates) throw new MockError("unavailable", "This copy of keefast doesn't update itself: download the new version from its release page.");
      // Restarting would lose what isn't saved, as the app refuses (`updates::unsaved_changes`).
      const unsaved = ctx.state.vaults.find((v) => !v.locked && (v.unsaved || v.saving));
      if (unsaved) throw new MockError("conflict", `Save ${unsaved.name} before updating: keefast restarts to update.`);
      const draft = ctx.state.editorDraft;
      if (draft !== null) throw new MockError("conflict", draft ? `Finish editing “${draft}” before updating: keefast restarts to update.` : "Finish the new Entry before updating: keefast restarts to update.");
      const update = mockRelease(ctx.state.release ?? "0.2.0");
      [0, 0.25, 0.5, 0.75, 1].forEach((progress, step) => setTimeout(() => setUpdates({ kind: "downloading", update, progress }), step * 500));
      setTimeout(() => {
        ctx.state.updates = { ...ctx.state.updates, currentVersion: update.version };
        ctx.state.release = null;
        setUpdates({ kind: "upToDate", checkedAt: Math.floor(Date.now() / 1000) });
      }, 3000);
      return null;
    }),
    openReleasePage: command(() => null),
  } satisfies Partial<Commands>;
}
