// The mock backend: every command and event of the Tauri app, over the prototype's fake Vaults,
// in memory, so the UI runs in a normal browser (`pnpm dev:mock`). Crude where the real thing
// needs the OS (file dialogs answer with made-up paths, the clipboard is the browser's), but
// every command answers in the real one's shape, emits `workspaceChanged` after changes, and
// fails the way the real one does for the cases screens show (a wrong master key, a name taken).
//
// This file only puts it together. Each area's commands are in `commands/<area>.ts`, so a new
// command touches its area's file alone; they share `context.ts` (the state, the events, and the
// helpers several areas use), `model.ts` (the fake Vaults' Groups and Entries) and `command.ts`
// (how a command answers). The scenes below are in `scenes.ts`.
//
// Driving it from the console or agent-browser, for states a screen must show:
//   __keefastMock.simulate("pairing" | "access" | "access-form" | "login" | "lockUnsaved" | "quitUnsaved" | "merge" | "saveFailed"
//     | "unlocked-none" | "closed" | "dropbox-disconnected" | "sync-offline" | "sync-error" | "sync-revoked" | "unwatched"
//     | "browserError" | "browserNone" | "browserServed" | "configError" | "noTray" | "launched"
//     | "globalShortcuts" | "globalShortcuts-taken" | "globalShortcuts-portal" | "globalShortcuts-unsupported"
//     | "keyFileRemembered" | "closeUnsaved" | "drop-vault" | "drop-keyFile" | "drop-plugin"
//     | "updates-asked" | "update-available" | "update-manual" | "update-failed"
//     | "plugin-new" | "plugin-update" | "plugin-clash" | "plugin-key-changed" | "plugin-malformed"
//     | "plugin-keefast" | "plugin-fill" | "plugin-cancel" | "plugins-installed" | "plugins-dev-build"   (the Plugin scenes: ./plugin-store.ts)
//     | "agentHosts" | "agentPrompt" | "agentPrompt-shell" | "agentPrompt-http" | "agentPrompt-reveal"
//     | "agentPrompt-alwaysAsk" | "agentPrompt-resolve" (a Gateway's resolve of an Always ask Entry) | "agentPrompt-many"
//     | "agentPrompt-write" | "agentPrompt-create" | "agentPrompt-write-history" (a Gateway's change that drops a version)
//     | "agentPrompt-write-lost" (a change the history can't keep the replaced version of)
//     | "agentConsent" | "agentConsent-again"   (an MCP client pairing by OAuth; its code is ABCD-EFGH)
//     | "agentPairingRequest"   (Cursor on another machine asking the build server for a pairing;
//       the code keefast-agent connect printed there is W4TN-8HRC)
//     | "agentPairingRequest-stranger")   (a stranger's request, claiming Claude Code from
//       203.0.113.9, waiting ahead of that one: typing W4TN-8HRC into it is a wrong code)
//   __keefastMock.reset()
//   __keefastMock.dropFiles(["qr.png"], x, y)   (files dropped from the desktop at a point of the
//     window; dragging real files onto the page does the same. "blank.png" has no QR code in it)
// or load the page with `?mock=<same names>` (comma-separated), and `?mock=unlocked-none` to
// start with every Vault locked; `?latency=300` makes commands slow and out of order. The unlock
// password is anything but "wrong".

import type { Backend, Commands } from "../backend";
import { createContext } from "./context";
import { createSimulate, type MockScene } from "./scenes";
import { workspaceCommands } from "./commands/workspace";
import { pluginCommands } from "./commands/plugins";
import { vaultCommands } from "./commands/vaults";
import { copyCommands } from "./commands/copies";
import { groupCommands } from "./commands/groups";
import { entryCommands } from "./commands/entries";
import { healthCommands } from "./commands/health";
import { historyCommands } from "./commands/history";
import { totpCommands } from "./commands/totp";
import { fileCommands } from "./commands/files";
import { clipboardCommands } from "./commands/clipboard";
import { generatorCommands } from "./commands/generator";
import { settingsCommands } from "./commands/settings";
import { updateCommands } from "./commands/updates";
import { browserCommands } from "./commands/browser";
import { agentCommands } from "./commands/agents";
import { approverCommands } from "./commands/approver";
import { dropboxCommands } from "./commands/dropbox";

/** Each area's commands, by the file under `commands/` that has them. */
export const COMMAND_AREAS = {
  workspace: workspaceCommands,
  plugins: pluginCommands,
  vaults: vaultCommands,
  copies: copyCommands,
  groups: groupCommands,
  entries: entryCommands,
  health: healthCommands,
  history: historyCommands,
  totp: totpCommands,
  files: fileCommands,
  clipboard: clipboardCommands,
  generator: generatorCommands,
  settings: settingsCommands,
  updates: updateCommands,
  browser: browserCommands,
  agents: agentCommands,
  approver: approverCommands,
  dropbox: dropboxCommands,
};

type Factories = typeof COMMAND_AREAS;
/** All the areas' commands in one object: what `commands` must have, so a command no area has
 * fails the typecheck. */
type AreaCommands = UnionToIntersection<ReturnType<Factories[keyof Factories]>>;
type UnionToIntersection<U> = (U extends unknown ? (union: U) => void : never) extends (meet: infer I) => void ? I : never;

export type { MockScene } from "./scenes";
export { MOCK_CONSENT_CODE } from "./commands/approver";

export function createMockBackend(): Backend & {
  simulate(scene: MockScene): void;
  reset(): void;
  dropFiles(names: string[], x: number, y: number): void;
} {
  const ctx = createContext();
  // Every area's commands, together: each command belongs to one area alone, which
  // mock.test.ts checks, since spreading them would quietly keep the later of two.
  const commands: Commands = Object.assign({}, ...Object.values(COMMAND_AREAS).map((area) => area(ctx))) as AreaCommands;
  const simulate = createSimulate(ctx);

  const backend = {
    kind: "mock" as const,
    commands,
    events: ctx.events,
    simulate,
    dropFiles: ctx.dropFiles,
    reset: ctx.reset,
  };
  if (typeof window !== "undefined") {
    (window as unknown as { __keefastMock: typeof backend }).__keefastMock = backend;
    const scenes = new URLSearchParams(window.location.search).get("mock");
    for (const scene of scenes?.split(",").filter(Boolean) ?? []) {
      // A scene that only sends an event waits for the UI to listen; the others set the state
      // the UI first reads.
      if (["merge", "saveFailed", "launched", "drop-vault", "drop-keyFile", "drop-plugin"].includes(scene)) setTimeout(() => simulate(scene as MockScene), 1000);
      else simulate(scene as MockScene);
    }
  }
  return backend;
}
